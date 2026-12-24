/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! REST API. `*.rest.xml` is walked here. There is no HTTP route. JSON-RPC is not included.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use indexmap::IndexMap;

use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::{lock, read, write};

use super::call;
use super::define::{ParamDef, Required};
use crate::context::{
    AnonymousAccess, AnonymousLogin, Authz, Error, ErrorKind, ExecutionContext, ExecutionContextFactory, Tarpit,
};
use crate::entity::{sensitive, EntityFacade};

/// The REST resources of a factory, read once from its components' `service/*.rest.xml` files.
struct Roots {
    resources: BTreeMap<String, Node>,
}

type Shared = RwLock<Arc<Roots>>;

/// Walk `path` through `*.rest.xml` and run the `<entity>` or `<service>` operation.
///
/// The first element is the root resource `name`. `method` is the HTTP method, in any case, and
/// comes from the request, never from the parameters. The errors have kinds the web layer maps to
/// status codes: not found, method not allowed, and authentication required.
///
/// # Errors
///
/// Returns an error when the path or method is not served, or the operation fails.
pub fn run(path: &[&str], method: &str, parameters: &BTreeMap<String, Value>) -> Result<Value, Error> {
    let [root_name, ..] = path else {
        return Err(Error::of_kind(
            ErrorKind::NotFound,
            "Cannot run REST service with no path",
        ));
    };
    let method = method.trim().to_ascii_lowercase();
    let mut params = parameters.clone();
    let mut roots = current_roots()?;
    // As Java's `getRootResourceNode`: a root not loaded reads the REST files again, for one added since. Here at
    // most once in ten seconds, so requests for unknown roots do not read the files each time.
    if !roots.resources.contains_key(*root_name) && miss_reload_due() {
        roots = reload_current_roots()?;
    }
    let root = roots.resources.get(*root_name).ok_or_else(|| {
        Error::of_kind(
            ErrorKind::NotFound,
            format!("Service REST API root resource not found with name {root_name}"),
        )
    })?;
    root.visit(path, 0, &method, &mut params)
}

/// `RestApi.getFreshRootResources` for the tools dashboard: each root resource with its `name`, `displayName`,
/// `description`, the counts of paths and methods under it (`childPaths`, `childMethods`), and its child resources by
/// name (`resourceMap`). Java's `methodMap` of handler objects, read only by its LLM browse tool, is not here.
///
/// # Errors
///
/// Returns an error when no context is entered.
pub fn root_resource_infos() -> Result<Vec<Value>, Error> {
    // Java's `getFreshRootResources` reads the files again.
    let roots = reload_current_roots()?;
    Ok(roots.resources.values().map(|node| resource_info(node, true)).collect())
}

/// Resolve a resource path (without `/rest/s1`) and HTTP method to its service and path parameter names.
/// Uses dispatch's named-resource-before-id rule. This neither executes nor authorizes a call;
/// consumers must still enforce authorization when executing the returned service.
pub fn resolve_service(path: &str, method: &str) -> Result<Value, Error> {
    let parts: Vec<_> = path
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let roots = current_roots()?;
    let not_found = || Error::new("REST root resource not found");
    let (root, below) = parts.split_first().ok_or_else(not_found)?;
    let mut node = roots.resources.get(*root).ok_or_else(not_found)?;
    let mut path_parameters = Vec::new();
    for part in below {
        node = node
            .resources
            .get(*part)
            .or(node.id.as_deref())
            .ok_or_else(|| Error::new("REST resource not found"))?;
        if node.is_id {
            path_parameters.push(Value::string(&node.name));
        }
        if node.is_id && node.allow_extra_path {
            break;
        }
    }
    if !node.methods.contains_key(&method.to_ascii_lowercase()) {
        if let Some(id) = node.id.as_deref().filter(|id| id.allow_extra_path) {
            node = id;
            path_parameters.push(Value::string(&node.name));
        }
    }
    let operation = node
        .methods
        .get(&method.to_ascii_lowercase())
        .ok_or_else(|| Error::new("REST method not found"))?;
    let Operation::Service { name, .. } = operation else {
        return Err(Error::new("REST method is not backed by a service"));
    };
    Ok(Value::Map(moqui_lib::object::ValueMap::from_iter([
        ("serviceName".to_string(), Value::string(name)),
        (
            "path".to_string(),
            Value::string(format!("/rest/s1/{}", parts.join("/"))),
        ),
        ("pathParameters".to_string(), Value::List(path_parameters)),
        ("method".to_string(), Value::string(method.to_ascii_lowercase())),
    ])))
}

/// The `key-scope` of the resource at `names` (the path's names after `/rest/s1`, `..` already resolved): the scopes
/// whose keys, each made for one service alone (`UserLoginKey.scope`, `user::get_scoped_key`), sign a request in there,
/// declared on the resource or the nearest resource above it. Empty for a path no resource serves, and with no
/// context entered: a scoped key is then refused, as on any other path.
#[must_use]
pub fn key_scopes(names: &[String]) -> Arc<[String]> {
    let empty = || Arc::from(Vec::new());
    let Ok(roots) = current_roots() else {
        return empty();
    };
    let Some((root, below)) = names.split_first() else {
        return empty();
    };
    let Some(mut node) = roots.resources.get(root.as_str()) else {
        return empty();
    };
    for part in below {
        if node.is_id && node.allow_extra_path {
            break;
        }
        match node.resources.get(part.as_str()).or(node.id.as_deref()) {
            Some(next) => node = next,
            None => return empty(),
        }
    }
    // as the dispatcher: a resource with no method of its own is served by its id that takes the extra path
    if node.methods.is_empty() {
        if let Some(id) = node.id.as_deref().filter(|id| id.allow_extra_path) {
            node = id;
        }
    }
    Arc::clone(&node.key_scopes)
}

/// One REST operation ([`rest_operations`]): its path below `/rest/s1` as the `AT_REST_PATH` artifact names it (an id
/// as `{name}`), its method in lower case, what it runs, the description of its resource (else the display name) and
/// its `require-authentication` (`true`, `false`, `anonymous-view`, `anonymous-all`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestOp {
    pub path: String,
    pub method: String,
    pub runs: RestRuns,
    pub description: String,
    pub require_authentication: String,
}

/// What a REST operation runs: a service, or an entity operation (`one`, `list`, `count`, `create`, `update`,
/// `store`, `delete`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestRuns {
    Service(String),
    Entity { entity: String, operation: String },
}

impl RestRuns {
    /// The service or entity name.
    pub fn name(&self) -> &str {
        match self {
            RestRuns::Service(name) => name,
            RestRuns::Entity { entity, .. } => entity,
        }
    }

    /// The service a call runs: the service, or for an entity write its entity-auto service (`update#<entity>`).
    pub fn service_name(&self) -> Option<String> {
        match self {
            RestRuns::Service(name) => Some(name.clone()),
            RestRuns::Entity { entity, operation } => {
                matches!(operation.as_str(), "create" | "update" | "store" | "delete")
                    .then(|| format!("{operation}#{entity}"))
            }
        }
    }
}

/// Every operation of the entered context's REST resources, in path and method order: what discovery lists
/// (plans: assist agent security granularity, phase 4). Nothing is run or authorized.
///
/// # Errors
///
/// Returns an error when no context is entered.
pub fn rest_operations() -> Result<Vec<RestOp>, Error> {
    fn collect(node: &Node, out: &mut Vec<RestOp>) {
        let description = node
            .description
            .clone()
            .or_else(|| node.display_name.clone())
            .unwrap_or_default();
        for (method, operation) in &node.methods {
            let (runs, require_authentication) = match operation {
                Operation::Service {
                    name,
                    require_authentication,
                } => (RestRuns::Service(name.clone()), require_authentication),
                Operation::Entity {
                    name,
                    operation,
                    require_authentication,
                    ..
                } => (
                    RestRuns::Entity {
                        entity: name.clone(),
                        operation: operation.clone(),
                    },
                    require_authentication,
                ),
            };
            out.push(RestOp {
                path: node.full_path.clone(),
                method: method.to_ascii_lowercase(),
                runs,
                description: description.clone(),
                require_authentication: require_authentication.clone(),
            });
        }
        for child in node.resources.values() {
            collect(child, out);
        }
        if let Some(id) = &node.id {
            collect(id, out);
        }
    }
    let roots = current_roots()?;
    let mut out = Vec::new();
    for root in roots.resources.values() {
        collect(root, &mut out);
    }
    Ok(out)
}

/// Whether the current user may call `method` at `path` (below `/rest/s1`, its ids as values or as `{name}`), judged
/// by the `AT_REST_PATH` frames a call pushes ([`PathFrame::push`]): each resource of the path with the method's
/// action, authorization required of the last when it requires authentication, an `anonymous-*` resource granting
/// what is under it, and a login asked for by the method. The frames are a check on a fresh stack, asked and not used:
/// not artifact hits, not counted against the tarpits. The service or entity the operation runs checks its own when it
/// runs, and is not asked here. Being isolated, the check does not see what a request's frames below `/rest` would add:
/// an inheritable grant or a deny on the webroot screens a call comes through.
///
/// # Errors
///
/// Returns `ErrorKind::NotFound` when no resource serves `path`, `ErrorKind::MethodNotAllowed` when it has no such
/// method, and an error when no context is entered.
pub fn operation_permitted(path: &str, method: &str) -> Result<bool, Error> {
    Ok(operation_decision(path, method)? == crate::screen::PathDecision::Permitted)
}

/// [`operation_permitted`], with the frame that refuses: `AT_REST_PATH`, the resource's path and the action.
///
/// # Errors
///
/// As [`operation_permitted`].
pub fn operation_decision(path: &str, method: &str) -> Result<crate::screen::PathDecision, Error> {
    use crate::screen::{PathDecision, PathRefusal};
    let method = method.trim().to_ascii_lowercase();
    let roots = current_roots()?;
    let parts: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let not_found = || Error::of_kind(ErrorKind::NotFound, format!("No REST resource at {path}"));
    let (root, below) = parts.split_first().ok_or_else(not_found)?;
    let mut node = roots.resources.get(*root).ok_or_else(not_found)?;
    let mut chain: Vec<&Node> = vec![node];
    for part in below {
        if node.is_id && node.allow_extra_path {
            break;
        }
        node = node.resources.get(*part).or(node.id.as_deref()).ok_or_else(not_found)?;
        chain.push(node);
    }
    // the frames from here on are pushed with no path left below them, so each requires authorization as a call's
    // last frame does (`Node::finish`)
    let last_from = chain.len() - 1;
    // as the dispatcher: a resource with no such method is served by its id that takes the extra path
    if !node.methods.contains_key(&method) {
        if let Some(id) = node.id.as_deref().filter(|id| id.allow_extra_path) {
            node = id;
            chain.push(node);
        }
    }
    let Some(operation) = node.methods.get(&method) else {
        return Err(Error::of_kind(
            ErrorKind::MethodNotAllowed,
            format!("Method {method} not supported at {path}"),
        ));
    };
    let action = action_from_method(&method);
    let refusal = |node: &Node, denied_by_record: bool| {
        PathDecision::Refused(PathRefusal {
            artifact_type: "AT_REST_PATH".to_string(),
            name: node.full_path.clone(),
            action: action.to_string(),
            denied_by_record,
        })
    };
    let mut check = CheckFrames::begin();
    for (index, step) in chain.iter().enumerate() {
        let last = index >= last_from;
        let pushed = ExecutionContext::with_current(|ec| {
            let pushed = ec.push_checked(
                "AT_REST_PATH",
                &step.full_path,
                action,
                Authz::required_if(last && auth_required(&step.require_authentication)),
                Tarpit::Skip,
                None,
            );
            if pushed.is_ok() {
                ec.untrack_hit();
                if let Some(access) = AnonymousAccess::from_mode(&step.require_authentication) {
                    ec.grant_anonymous(access, None);
                }
            }
            pushed
        });
        match pushed {
            Some(Ok(())) => check.pushed += 1,
            Some(Err(error)) => return Ok(refusal(step, crate::user::denied_by_record(&error))),
            None => return Err(Error::new("no execution context is entered")),
        }
    }
    let operation_auth = match operation {
        Operation::Service {
            require_authentication, ..
        }
        | Operation::Entity {
            require_authentication, ..
        } => require_authentication,
    };
    // as `require_user`: any mode but false and the anonymous ones wants a login
    if require_user(operation_auth, "call it").is_err() {
        return Ok(refusal(node, false));
    }
    Ok(PathDecision::Permitted)
}

/// The frames of an [`operation_decision`] check, on a stack of their own: popped, and the stack the check set aside
/// put back, when it drops.
struct CheckFrames {
    pushed: usize,
    base: Option<usize>,
}

impl CheckFrames {
    fn begin() -> Self {
        Self {
            pushed: 0,
            base: ExecutionContext::with_current(ExecutionContext::begin_isolated_check),
        }
    }
}

impl Drop for CheckFrames {
    fn drop(&mut self) {
        ExecutionContext::with_current(|ec| {
            for _ in 0..self.pushed {
                let _ = ec.pop();
            }
            if let Some(base) = self.base {
                ec.end_isolated_check(base);
            }
        });
    }
}

fn resource_info(node: &Node, with_children: bool) -> Value {
    let text = |value: &Option<String>| value.as_deref().map_or(Value::Null, Value::string);
    let mut map = IndexMap::default();
    map.insert("name".to_string(), Value::string(&node.name));
    map.insert("displayName".to_string(), text(&node.display_name));
    map.insert("description".to_string(), text(&node.description));
    map.insert(
        "childPaths".to_string(),
        Value::I64(i64::try_from(node.path_count()).unwrap_or(i64::MAX)),
    );
    map.insert(
        "childMethods".to_string(),
        Value::I64(i64::try_from(node.method_count()).unwrap_or(i64::MAX)),
    );
    if with_children {
        map.insert(
            "resourceMap".to_string(),
            Value::Map(
                node.resources
                    .iter()
                    .map(|(name, child)| (name.clone(), resource_info(child, false)))
                    .collect(),
            ),
        );
    }
    Value::Map(map)
}

impl Node {
    /// Java's `childPaths`: each child resource and id, and the paths under them.
    fn path_count(&self) -> usize {
        self.resources
            .values()
            .map(|child| 1 + child.path_count())
            .sum::<usize>()
            + self.id.as_ref().map_or(0, |id| 1 + id.path_count())
    }

    fn method_count(&self) -> usize {
        self.methods.len()
            + self.resources.values().map(Node::method_count).sum::<usize>()
            + self.id.as_ref().map_or(0, |id| id.method_count())
    }
}

fn current_roots() -> Result<Arc<Roots>, Error> {
    let factory = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()))
        .ok_or_else(|| Error::new("no execution context is entered"))?;
    Ok(roots_of(&factory))
}

/// True at most once in ten seconds, process wide.
fn miss_reload_due() -> bool {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut last = lock(&LAST);
    let due = last.is_none_or(|at| at.elapsed() >= std::time::Duration::from_secs(10));
    if due {
        *last = Some(std::time::Instant::now());
    }
    due
}

/// Read the entered context's REST files again and keep what they define now (plans/archive/design-dev-aide.md 6.1, F6).
/// Answers how many root resources they define.
///
/// # Errors
///
/// Returns an error when no context is entered.
pub fn reload_roots() -> Result<usize, Error> {
    Ok(reload_current_roots()?.resources.len())
}

/// Read the REST files again and keep what they define now.
fn reload_current_roots() -> Result<Arc<Roots>, Error> {
    let factory = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()))
        .ok_or_else(|| Error::new("no execution context is entered"))?;
    let shared = factory.extension::<Shared>(|factory| RwLock::new(Arc::new(load(factory))));
    let fresh = Arc::new(load(&factory));
    *write(&shared) = Arc::clone(&fresh);
    Ok(fresh)
}

fn roots_of(factory: &ExecutionContextFactory) -> Arc<Roots> {
    let shared = factory.extension::<Shared>(|factory| RwLock::new(Arc::new(load(factory))));
    let guard = read(&shared);
    Arc::clone(&guard)
}

/// Read every component's REST files. A file that does not load is logged and left out, so one bad
/// file never takes the other resources down. A later file with the same root name replaces an earlier one.
fn load(factory: &ExecutionContextFactory) -> Roots {
    let mut resources = BTreeMap::new();
    for component in factory.components().iter() {
        let dir = component.location.join("service");
        load_dir(&mut resources, &dir);
    }
    tracing::info!(roots = resources.len(), "loaded REST API resources");
    Roots { resources }
}

fn load_dir(resources: &mut BTreeMap<String, Node>, dir: &Path) {
    let Ok(read) = moqui_lib::vfs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = read
        .iter()
        .map(moqui_lib::vfs::DirEntry::path)
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".rest.xml"))
        })
        .collect();
    paths.sort();
    for path in paths {
        if let Err(err) = insert_file(resources, &path) {
            tracing::error!(file = %path.display(), error = %err, "REST file did not load");
        }
    }
}

fn insert_file(roots: &mut BTreeMap<String, Node>, path: &Path) -> Result<(), Error> {
    let root = MNode::parse_file(path)?;
    if !root.has_name("resource") {
        return Err(Error::new(format!(
            "{} root is {} and not resource",
            path.display(),
            root.name()
        )));
    }
    let node = node_from(&root, "true", &Arc::from(Vec::new()), "", false)?;
    if roots.contains_key(&node.name) {
        tracing::warn!(resource = %node.name, file = %path.display(), "REST root resource replaced by a later file");
    }
    roots.insert(node.name.clone(), node);
    Ok(())
}

/// Replace a factory's resources with those in `paths`, for tests that bring their own files.
#[cfg(any(test, feature = "test-support"))]
pub fn install(factory: &Arc<ExecutionContextFactory>, paths: &[PathBuf]) {
    let mut resources = BTreeMap::new();
    for path in paths {
        insert_file(&mut resources, path).expect("rest file");
    }
    let shared = factory.extension::<Shared>(|_| {
        RwLock::new(Arc::new(Roots {
            resources: BTreeMap::new(),
        }))
    });
    *write(&shared) = Arc::new(Roots { resources });
}

struct Node {
    name: String,
    /// `displayName` and `description` of a resource, for the tools REST API list.
    display_name: Option<String>,
    description: Option<String>,
    is_id: bool,
    allow_extra_path: bool,
    /// The `AT_REST_PATH` artifact name: `/` and each name from the root, an id as `{name}`, as Java `getFullPathName`.
    full_path: String,
    /// `require-authentication` of the resource, else of its parent, else `true`.
    require_authentication: String,
    /// `key-scope` of the resource, else of its parent: the scopes of the keys made for one service alone
    /// (`UserLoginKey.scope`) that sign a request in here ([`key_scopes`]).
    key_scopes: Arc<[String]>,
    methods: BTreeMap<String, Operation>,
    resources: BTreeMap<String, Node>,
    id: Option<Box<Node>>,
}

enum Operation {
    Service {
        name: String,
        require_authentication: String,
    },
    Entity {
        name: String,
        master_name: Option<String>,
        operation: String,
        require_authentication: String,
    },
}

fn node_from(
    node: &MNode,
    parent_auth: &str,
    parent_scopes: &Arc<[String]>,
    parent_path: &str,
    is_id: bool,
) -> Result<Node, Error> {
    let name = node.attribute("name").unwrap_or_default();
    if name.is_empty() {
        return Err(Error::new("REST resource is missing a name"));
    }
    // An empty value inherits, as Java's `?:`.
    let auth = node
        .attribute("require-authentication")
        .filter(|mode| !mode.is_empty())
        .unwrap_or_else(|| parent_auth.to_string());
    // as require-authentication: a resource's own, else its parent's; only the scopes a key is made for alone
    // (`user::KEY_SCOPES`), so no REST file opts into another service's keys (an MCP access token, a presenter's)
    let scopes: Arc<[String]> = match node.attribute("key-scope").filter(|scopes| !scopes.trim().is_empty()) {
        Some(scopes) => scopes
            .split([' ', ','])
            .filter(|scope| !scope.is_empty())
            .filter(|scope| {
                let known = crate::user::KEY_SCOPES.contains(scope);
                if !known {
                    tracing::error!("the REST key-scope {scope} is not a scope a key is made for; it is left out");
                }
                known
            })
            .map(str::to_string)
            .collect(),
        None => Arc::clone(parent_scopes),
    };
    let full_path = if is_id {
        format!("{parent_path}/{{{name}}}")
    } else {
        format!("{parent_path}/{name}")
    };
    let mut methods = BTreeMap::new();
    let mut resources = BTreeMap::new();
    let mut id = None;
    for child in node.child_iter() {
        match &*child.name_rc() {
            "method" => {
                // Keyed by `type` as written, as Java's `methodMap`, so a `type="GET"` is never matched. A method
                // that does not load is logged and left out and the rest of the file served (Java skips an unknown
                // operation, keys a missing type by null, keeps a missing name, fails the file with no operation).
                let verb = child.attribute("type").unwrap_or_default();
                let operation = if verb.is_empty() {
                    Err(Error::new("REST method is missing a type"))
                } else {
                    operation_from(&child, &auth)
                };
                match operation {
                    Ok(operation) => {
                        methods.insert(verb, operation);
                    }
                    Err(err) => {
                        tracing::error!(resource = %full_path, method = %verb, error = %err, "REST method left out")
                    }
                }
            }
            "resource" => {
                let child_node = node_from(&child, &auth, &scopes, &full_path, false)?;
                resources.insert(child_node.name.clone(), child_node);
            }
            "id" => id = Some(Box::new(node_from(&child, &auth, &scopes, &full_path, true)?)),
            _ => {}
        }
    }
    Ok(Node {
        name,
        display_name: node.attribute("displayName").filter(|text| !text.is_empty()),
        description: node.attribute("description").filter(|text| !text.is_empty()),
        is_id,
        allow_extra_path: is_id && node.attribute_is("allow-extra-path", "true"),
        full_path,
        require_authentication: auth,
        key_scopes: scopes,
        methods,
        resources,
        id,
    })
}

fn operation_from(method: &MNode, parent_auth: &str) -> Result<Operation, Error> {
    let auth = method
        .attribute("require-authentication")
        .filter(|mode| !mode.is_empty())
        .unwrap_or_else(|| parent_auth.to_string());
    let body = method
        .children()
        .into_iter()
        .next()
        .ok_or_else(|| Error::new("REST method has no operation"))?;
    match &*body.name_rc() {
        "service" => {
            let name = body.attribute("name").unwrap_or_default();
            if name.is_empty() {
                return Err(Error::new("REST service operation is missing a name"));
            }
            Ok(Operation::Service {
                name,
                require_authentication: auth,
            })
        }
        "entity" => {
            let name = body.attribute("name").unwrap_or_default();
            let operation = body.attribute("operation").unwrap_or_default();
            if name.is_empty() || operation.is_empty() {
                return Err(Error::new("REST entity operation is missing a name or operation"));
            }
            Ok(Operation::Entity {
                name,
                master_name: body.attribute("masterName").filter(|text| !text.is_empty()),
                operation,
                require_authentication: auth,
            })
        }
        other => Err(Error::new(format!("REST method operation {other} is not supported"))),
    }
}

impl Node {
    fn visit(
        &self,
        path: &[&str],
        index: usize,
        method: &str,
        params: &mut BTreeMap<String, Value>,
    ) -> Result<Value, Error> {
        let index = if self.is_id {
            self.bind_id(path, index, params);
            if self.allow_extra_path {
                path.len().saturating_sub(1)
            } else {
                index
            }
        } else {
            index
        };
        self.finish(path, index, method, params)
    }

    fn bind_id(&self, path: &[&str], index: usize, params: &mut BTreeMap<String, Value>) {
        if self.allow_extra_path {
            let items = path
                .get(index..)
                .unwrap_or(&[])
                .iter()
                .copied()
                .map(Value::string)
                .collect();
            params.insert(self.name.clone(), Value::List(items));
            return;
        }
        let value = path.get(index).copied().unwrap_or("");
        params.insert(self.name.clone(), Value::string(value));
    }

    fn finish(
        &self,
        path: &[&str],
        index: usize,
        method: &str,
        params: &mut BTreeMap<String, Value>,
    ) -> Result<Value, Error> {
        let next = index + 1;
        let more = path.len() > next;
        // The frame for this path, checked only when it is the last and requires authentication, as Java
        // `visitChildOrRun`. It is popped, and an anonymous login undone, when the guard drops.
        let mut frame = PathFrame::default();
        frame.push(
            self,
            method,
            Authz::required_if(!more && auth_required(&self.require_authentication)),
        )?;
        frame.apply_anonymous(&self.require_authentication)?;
        if more {
            let segment = path[next];
            if let Some(child) = self.resources.get(segment) {
                return child.visit(path, next, method, params);
            }
            if let Some(id) = &self.id {
                return id.visit(path, next, method, params);
            }
            // the resources of the level only for a signed-in caller: nobody gets a plain answer (SEC-RTE-13)
            if crate::user::current_username().ok().flatten().is_none() {
                return Err(Error::of_kind(ErrorKind::NotFound, "Resource not found"));
            }
            let names = self.resources.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
            return Err(Error::of_kind(
                ErrorKind::NotFound,
                format!(
                    "Resource {segment} not valid, index {index} in path {}; resources available are {names}",
                    path.join("/")
                ),
            ));
        }
        if !self.methods.contains_key(method) {
            if let Some(id) = &self.id {
                if id.allow_extra_path {
                    return id.visit(path, next, method, params);
                }
            }
            return Err(Error::of_kind(
                ErrorKind::MethodNotAllowed,
                format!("Method {method} not supported at {}", path.join("/")),
            ));
        }
        let operation = &self.methods[method];
        // The request's route is this endpoint, not the `rest.xml` transition it came through.
        for (key, value) in [
            ("type", Some(Value::string("AT_REST_PATH"))),
            ("name", Some(Value::string(&self.full_path))),
            ("action", Some(Value::string(action_from_method(method)))),
            ("sub_type", None),
        ] {
            crate::web::set_attribute(&format!("moqui.telemetry.artifact.{key}"), value);
        }
        match operation {
            Operation::Service {
                name,
                require_authentication,
            } => run_service(name, require_authentication, params),
            Operation::Entity {
                name,
                master_name,
                operation,
                require_authentication,
            } => run_entity(name, master_name.as_deref(), operation, require_authentication, params),
        }
    }
}

/// `true` or empty `require-authentication`.
fn auth_required(mode: &str) -> bool {
    mode.is_empty() || mode == "true"
}

/// Java `actionByMethodMap`. A method not in it, which has no operation anyway, is checked as view.
fn action_from_method(method: &str) -> &'static str {
    match method {
        "patch" | "put" => "update",
        "post" => "create",
        "delete" => "delete",
        _ => "view",
    }
}

/// The `AT_REST_PATH` frame of one path node, and an anonymous login it made.
#[derive(Default)]
struct PathFrame {
    pushed: bool,
    anonymous: AnonymousLogin,
}

impl PathFrame {
    /// Push the frame, not counted as an artifact hit. A denied push is an authentication error when no one is
    /// logged in, so the client is asked to log in: the Java sent 403 there.
    fn push(&mut self, node: &Node, method: &str, authz: Authz) -> Result<(), Error> {
        let outcome = ExecutionContext::with_current(|ec| {
            ec.push_checked(
                "AT_REST_PATH",
                &node.full_path,
                action_from_method(method),
                authz,
                Tarpit::Count,
                None,
            )?;
            ec.untrack_hit();
            Ok::<(), Error>(())
        });
        match outcome {
            Some(Ok(())) => {
                self.pushed = true;
                Ok(())
            }
            Some(Err(err)) => {
                if err.denied().is_some() && crate::user::current_username()?.is_none() {
                    return Err(Error::of_kind(
                        ErrorKind::AuthenticationRequired,
                        format!("User must be logged in for REST path {}", node.full_path),
                    ));
                }
                Err(err)
            }
            None => Ok(()),
        }
    }

    /// `anonymous-all` and `anonymous-view` mark the top frame inheritable for whoever runs under it, then log in
    /// the anonymous user when no one is logged in. A session that cannot be read fails the path.
    fn apply_anonymous(&mut self, mode: &str) -> Result<(), Error> {
        let Some(access) = AnonymousAccess::from_mode(mode) else {
            return Ok(());
        };
        ExecutionContext::with_current(|ec| ec.grant_anonymous(access, None));
        self.anonymous.begin()
    }
}

impl Drop for PathFrame {
    fn drop(&mut self) {
        // The login ends before the frame pops.
        self.anonymous.end();
        if self.pushed {
            ExecutionContext::with_current(|ec| {
                let _ = ec.pop();
            });
        }
    }
}

fn run_service(name: &str, auth: &str, params: &BTreeMap<String, Value>) -> Result<Value, Error> {
    require_user(auth, &format!("call service {name}"))?;
    // The method's own `anonymous-*` marks the last path frame, as Java `MethodService.run`.
    let mut anonymous = PathFrame::default();
    anonymous.apply_anonymous(auth)?;
    // an entity value in it is its fields, as in the maps, without those entity REST leaves out
    let mut reader = crate::script::AnswerReader::default();
    let mut result: BTreeMap<String, Value> = call::sync(name, params)?
        .into_iter()
        .map(|(name, value)| (name, crate::script::host::json_plain(value, &mut reader)))
        .collect();
    remove_result_nulls(&mut result);
    // As Java's `RestResult`, the password fields of a `UserAccount` are left out wherever they are in the result, and so
    // are the `customFields` of the records in it
    Ok(crate::entity::custom_fields::strip_custom_fields(
        sensitive::strip_user_account_secrets(value_map(result)),
    ))
}

/// Java's `nestedRemoveNullsFromResultMap`: the null out-parameters are left out, and the null fields of an entity
/// value and of the maps that lead a list. Entity values are maps here, so a plain map out-parameter loses its null
/// entries too, where Java keeps them.
fn remove_result_nulls(result: &mut BTreeMap<String, Value>) {
    result.retain(|_, value| !value.is_null());
    for value in result.values_mut() {
        match value {
            Value::Map(map) => map.retain(|_, field| !field.is_null()),
            Value::List(items) => {
                for item in items {
                    let Value::Map(map) = item else {
                        break;
                    };
                    map.retain(|_, field| !field.is_null());
                }
            }
            _ => {}
        }
    }
}

fn run_entity(
    name: &str,
    master_name: Option<&str>,
    operation: &str,
    auth: &str,
    params: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    require_user(auth, &format!("operation {operation} on entity {name}"))?;
    let mut anonymous = PathFrame::default();
    anonymous.apply_anonymous(auth)?;
    let facade = current_facade()?;
    // As Java's `RestApi`, identity-admin entities are never readable here; secret-config reads are allowed on a
    // declared resource and writes need ADMIN. `UserAccount` writes lose the password and the identity fields, whoever
    // the caller. Results never carry the password fields.
    let full_name = facade
        .with_entity(name, |entity, _, _| Ok(entity.full_name.clone()))
        .unwrap_or_else(|_| name.to_string());
    let refused = |what: &str| {
        Err(Error::of_kind(
            ErrorKind::Unauthorized,
            format!("Entity {full_name} is not {what} through this REST resource"),
        ))
    };
    let result = match operation {
        "list" | "one" | "count"
            if sensitive::is_identity_admin_entity(&full_name)
                // the Tools database entities: their own services only (DatabaseConnection's password among them)
                || sensitive::is_audit_entity(&full_name)
                // and what its own definition closes to generic access, a view over it included
                || sensitive::is_closed_by_definition(&facade, name) =>
        {
            return refused("available")
        }
        "list" | "one" => find_entity(&facade, name, master_name, operation, params),
        "count" => count_entity(&facade, name, params),
        "create" | "update" | "store" | "delete" => {
            // the restricted entities, and those only their own services write (the entity audit log, Monitor's
            // recovery and ingest rows, the service jobs); a secret-config entity by ADMIN only; a mail account's own
            // server, an ADMIN's write included: the rule of every generic write (call::generic_entity_refusal)
            if call::generic_entity_refusal(&facade, name, params)?.is_some() {
                return refused("writable");
            }
            // a `UserAccount` write takes neither the password fields nor the identity fields, an ADMIN's included: those
            // are changed through `update#UserAccount` and the password services, whose rules (another account that holds
            // more access than the caller, a recent sign-in for the email address) an entity write would pass by
            // (plans/archive/Security-Review-Medium.md SEC-ADM-81)
            let mut parms = params.clone();
            if operation != "delete" && sensitive::is_user_account_entity(&full_name) {
                sensitive::remove_user_account_secrets(&mut parms);
                sensitive::remove_user_account_identity(&mut parms);
            }
            // its custom fields too: only the ones the user may change
            if operation != "delete" {
                if let Some(refusal) = crate::entity::custom_fields::write_refusal(&facade, name, params) {
                    return Err(Error::of_kind(ErrorKind::Validation, refusal));
                }
            }
            // a posted `lastUpdatedStamp` is not written: the write takes the transaction's (call::posted_stamp_kept)
            if !call::posted_stamp_kept(&facade, operation, name, &parms) {
                parms.remove("lastUpdatedStamp");
            }
            let service = format!("{operation}#{name}");
            Ok(value_map(call::sync(&service, &parms)?))
        }
        other => Err(Error::new(format!(
            "Entity operation {other} not supported, must be one of: one, list, count, create, update, store, delete"
        ))),
    }?;
    // a view's alias may rename a password field: its origin decides, not its name
    let renamed = sensitive::secret_fields(&facade, name);
    Ok(sensitive::strip_fields(
        sensitive::strip_user_account_secrets(result),
        &renamed,
    ))
}

/// Java's `MethodEntity` one and list: the search form conditions of the parameters. `one` is the first row found,
/// without its null fields, or null; a list is at most 100 rows, or a page of at most `rest-max-page-size`
/// (`pageNoLimit` is not taken), with its page numbers for the response headers. A master name gives the master graph
/// of each row. Neither holds a password field, a restricted related entity, or an encrypted field's value.
fn find_entity(
    facade: &EntityFacade,
    name: &str,
    master_name: Option<&str>,
    operation: &str,
    params: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    // as entity REST, never a read without a limit: `pageNoLimit` is not taken from a request (SEC-RTE-14)
    let mut params = params.clone();
    params.remove("pageNoLimit");
    let params = &params;
    let find = facade
        .find(name)?
        .generic_input(true)
        .search_form_map(params, &BTreeMap::new(), "", "", false)?
        .find;
    let master = master_name.filter(|master| !master.is_empty());
    // the answer holds no password field, and an encrypted field only as `<field>IsSet` (SEC-DAT-03, SEC-MAIL-04),
    // in a master's related records too, where a restricted related entity is left out (SEC-RTE-06)
    let access = sensitive::generic_access(facade, name);
    let as_value = |row: &crate::entity::EntityValue| -> Result<Value, Error> {
        match master {
            Some(master) => Ok(crate::entity::query_rest::guarded_master_value(
                facade,
                row,
                master,
                crate::entity::query_rest::RecordGuard::Answer,
            )?),
            None => {
                // an empty encrypted field is kept here so the answer says it is not set
                let fields = row
                    .fields()
                    .iter()
                    .map(|(name, value)| (name.to_string(), value.clone()))
                    .filter(|(name, value)| !value.is_null() || access.encrypted.contains(name))
                    .collect();
                Ok(Value::Map(access.conceal(fields).into_iter().collect()))
            }
        }
    };
    if operation == "one" {
        return match find.one()? {
            Some(row) => as_value(&row),
            None => Ok(Value::Null),
        };
    }
    // at most 100 rows when no page is asked for, and a page asked for at most `rest-max-page-size`, as entity REST
    let max_page = crate::entity::query_rest::rest_max_page_size();
    let find = match find.limit_value() {
        None => find.limit(100),
        Some(limit) if limit > max_page => {
            let index = params
                .get("pageIndex")
                .and_then(|value| to_plain_string(value).parse::<i64>().ok())
                .unwrap_or(0)
                .max(0);
            find.offset(index.saturating_mul(max_page)).limit(max_page)
        }
        Some(_) => find,
    };
    let (limit, offset) = (find.limit_value(), find.offset_value());
    let total = find.clone().count()?;
    crate::entity::query_rest::note_page_info(limit, offset, params, total, false);
    let rows = find.list()?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        items.push(as_value(row)?);
    }
    Ok(Value::List(items))
}

/// Java's `MethodEntity` count: the search form conditions of the parameters, the total also in `X-Total-Count`.
fn count_entity(facade: &EntityFacade, name: &str, params: &BTreeMap<String, Value>) -> Result<Value, Error> {
    let count = facade
        .find(name)?
        .generic_input(true)
        .search_form_map(params, &BTreeMap::new(), "", "", false)?
        .find
        .count()?;
    crate::entity::query_rest::note_page_info(None, None, params, count, true);
    let mut entries = BTreeMap::new();
    entries.insert("count".to_string(), Value::I64(count));
    Ok(value_map(entries))
}

fn require_user(mode: &str, what: &str) -> Result<(), Error> {
    match mode {
        "false" | "anonymous-all" | "anonymous-view" => Ok(()),
        _ => {
            if crate::user::current_username()?.is_none() {
                Err(Error::of_kind(
                    ErrorKind::AuthenticationRequired,
                    format!("User must be logged in to {what}"),
                ))
            } else {
                Ok(())
            }
        }
    }
}

fn current_facade() -> Result<EntityFacade, Error> {
    ExecutionContext::with_current(|ctx| ctx.factory().entity())
        .flatten()
        .ok_or_else(|| Error::new("no entity facade is installed"))
}

fn value_map(entries: BTreeMap<String, Value>) -> Value {
    let stack = moqui_lib::context_stack::ContextStack::new();
    let frame = stack.shared_map();
    {
        let mut map = frame.borrow_mut();
        for (key, value) in entries {
            map.insert(key, value);
        }
    }
    drop(stack);
    unwrap_frame(frame)
}

fn unwrap_frame(frame: moqui_lib::context_stack::Frame) -> Value {
    Value::Map(match Rc::try_unwrap(frame) {
        Ok(cell) => cell.into_inner(),
        Err(frame) => frame.borrow().clone(),
    })
}

/// OpenAPI 3.1 for one service REST root. The caller strips `.json` and rejects YAML.
///
/// As Java's Swagger for a service method, the path parameters, then the other in-parameters as query parameters for
/// a method with no body (not those that are objects or arrays) or the in-parameters as the JSON body of a `post`,
/// `put` or `patch`, and the out-parameters as the response. A parameter with `entity-name` and `field-name` lists the
/// ids of that field's `Enumeration` or `StatusItem` type in `enum`, as `RestSchemaUtil.addParameterEnums`.
///
/// # Errors
///
/// Returns an error when the root name is missing or that root is not loaded.
pub(crate) fn openapi_document(segments: &[String]) -> Result<Value, Error> {
    let [root_name, below @ ..] = segments else {
        return Err(Error::of_kind(
            ErrorKind::BadRequest,
            "No root resource name specified in path",
        ));
    };
    let roots = current_roots()?;
    let root = roots.resources.get(root_name).ok_or_else(|| {
        Error::of_kind(
            ErrorKind::NotFound,
            format!("Service REST API root resource not found with name {root_name}"),
        )
    })?;
    let facade = current_facade().ok();
    let mut schemas = Schemas {
        facade: facade.as_ref(),
        enums: facade.as_ref().map(crate::entity::FieldEnums::new),
    };
    let mut paths = IndexMap::default();
    collect_paths(root, "", below, &[], &mut schemas, &mut paths);
    let mut info = IndexMap::default();
    info.insert("title".to_string(), Value::string(root_name));
    info.insert("version".to_string(), Value::string("1.0"));
    let mut server = IndexMap::default();
    server.insert("url".to_string(), Value::string("/rest/s1"));
    let mut doc = IndexMap::default();
    doc.insert("openapi".to_string(), Value::string("3.1.0"));
    doc.insert("info".to_string(), Value::Map(info));
    doc.insert("servers".to_string(), Value::List(vec![Value::Map(server)]));
    doc.insert("paths".to_string(), Value::Map(paths));
    Ok(Value::Map(doc))
}

/// What the parameter schemas of one document read: the entity model and the enumeration ids.
pub(crate) struct Schemas<'a> {
    facade: Option<&'a EntityFacade>,
    enums: Option<crate::entity::FieldEnums<'a>>,
}

impl<'a> Schemas<'a> {
    /// Schemas that read the entities of `facade` (none reads no enumeration ids).
    pub fn new(facade: Option<&'a EntityFacade>) -> Self {
        Self {
            facade,
            enums: facade.map(crate::entity::FieldEnums::new),
        }
    }
}

fn collect_paths(
    node: &Node,
    prefix: &str,
    descend: &[String],
    path_params: &[String],
    schemas: &mut Schemas<'_>,
    paths: &mut moqui_lib::object::ValueMap,
) {
    let here = join_path(prefix, node);
    let mut path_params = path_params.to_vec();
    if node.is_id {
        path_params.push(node.name.clone());
    }
    if let Some((next, rest)) = descend.split_first() {
        if let Some(child) = node.resources.get(next) {
            collect_paths(child, &here, rest, &path_params, schemas, paths);
            return;
        }
        if let Some(id) = &node.id {
            collect_paths(id, &here, rest, &path_params, schemas, paths);
        }
        return;
    }
    if !node.methods.is_empty() {
        paths.insert(here.clone(), method_object(&node.methods, &path_params, schemas));
    }
    if let Some(id) = &node.id {
        collect_paths(id, &here, &[], &path_params, schemas, paths);
    }
    for child in node.resources.values() {
        collect_paths(child, &here, &[], &path_params, schemas, paths);
    }
}

fn join_path(prefix: &str, node: &Node) -> String {
    let segment = if node.is_id {
        format!("{{{}}}", node.name)
    } else {
        node.name.clone()
    };
    if prefix.is_empty() {
        format!("/{segment}")
    } else {
        format!("{prefix}/{segment}")
    }
}

fn method_object(methods: &BTreeMap<String, Operation>, path_params: &[String], schemas: &mut Schemas<'_>) -> Value {
    let mut map = IndexMap::default();
    for (verb, operation) in methods {
        map.insert(verb.clone(), operation_object(verb, operation, path_params, schemas));
    }
    Value::Map(map)
}

fn operation_object(verb: &str, operation: &Operation, path_params: &[String], schemas: &mut Schemas<'_>) -> Value {
    let summary = match operation {
        Operation::Service { name, .. } => name.clone(),
        Operation::Entity { name, operation, .. } => format!("{operation} {name}"),
    };
    let mut success = IndexMap::default();
    success.insert("description".to_string(), Value::string("Success"));
    let mut denied = IndexMap::default();
    denied.insert("description".to_string(), Value::string("Authentication required"));
    let mut map = IndexMap::default();
    map.insert("summary".to_string(), Value::string(summary));
    if let Operation::Service { name, .. } = operation {
        service_parameters(name, verb, path_params, schemas, &mut map, &mut success);
    }
    let mut responses = IndexMap::default();
    responses.insert("200".to_string(), Value::Map(success));
    responses.insert("401".to_string(), Value::Map(denied));
    map.insert("responses".to_string(), Value::Map(responses));
    Value::Map(map)
}

/// The `parameters`, `requestBody` and response `content` of a service method. A service that is not defined, or
/// whose parameters do not expand, is logged and documented without them; Java's Swagger fails for it.
fn service_parameters(
    name: &str,
    verb: &str,
    path_params: &[String],
    schemas: &mut Schemas<'_>,
    operation: &mut moqui_lib::object::ValueMap,
    success: &mut moqui_lib::object::ValueMap,
) {
    let Some(def) = super::define::find(name) else {
        tracing::error!(
            service = name,
            "REST service not found, its parameters are left out of the OpenAPI"
        );
        return;
    };
    let in_params = match super::validate::declared_in(&def, schemas.facade) {
        Ok(params) => params,
        Err(err) => {
            tracing::error!(service = name, error = %err, "REST service parameters left out of the OpenAPI");
            return;
        }
    };
    let in_params: Vec<&ParamDef> = in_params
        .iter()
        .filter(|param| !param.name.is_empty() && param.required != Required::Disabled)
        .collect();
    let mut parameters = Vec::new();
    for path_param in path_params {
        let found = in_params.iter().find(|param| &param.name == path_param);
        let mut schema = IndexMap::default();
        schema.insert(
            "type".to_string(),
            Value::string(json_type(found.map_or("", |param| param.java_type.as_str()))),
        );
        if let Some(description) = found.and_then(|param| param.description.as_deref()) {
            schema.insert("description".to_string(), Value::string(description));
        }
        parameters.push(parameter_object(path_param, "path", true, schema));
    }
    let remaining: Vec<&ParamDef> = in_params
        .iter()
        .copied()
        .filter(|param| !path_params.contains(&param.name))
        .collect();
    if !remaining.is_empty() {
        if matches!(verb, "post" | "put" | "patch") {
            let mut json = IndexMap::default();
            json.insert("schema".to_string(), params_schema(&in_params, schemas));
            let mut content = IndexMap::default();
            content.insert("application/json".to_string(), Value::Map(json));
            let mut body = IndexMap::default();
            body.insert("required".to_string(), Value::Bool(true));
            body.insert("content".to_string(), Value::Map(content));
            operation.insert("requestBody".to_string(), Value::Map(body));
        } else {
            for param in remaining {
                // Query parameters, so no objects or arrays, as Java.
                if matches!(json_type(&param.java_type), "object" | "array") {
                    continue;
                }
                let schema = param_schema(param, schemas);
                parameters.push(parameter_object(&param.name, "query", false, schema));
            }
        }
    }
    if !parameters.is_empty() {
        operation.insert("parameters".to_string(), Value::List(parameters));
    }
    // merged by name, with the auto-parameters' fields
    let merged_out = super::define::merged_out_params(&def);
    let out_params: Vec<&ParamDef> = merged_out
        .iter()
        .filter(|param| !param.name.is_empty() && param.required != Required::Disabled)
        .collect();
    if !out_params.is_empty() {
        let mut json = IndexMap::default();
        json.insert("schema".to_string(), params_schema(&out_params, schemas));
        let mut content = IndexMap::default();
        content.insert("application/json".to_string(), Value::Map(json));
        success.insert("content".to_string(), Value::Map(content));
    }
}

fn parameter_object(name: &str, location: &str, required: bool, schema: moqui_lib::object::ValueMap) -> Value {
    let mut map = IndexMap::default();
    map.insert("name".to_string(), Value::string(name));
    map.insert("in".to_string(), Value::string(location));
    map.insert("required".to_string(), Value::Bool(required));
    map.insert("schema".to_string(), Value::Map(schema));
    Value::Map(map)
}

/// Java's `getJsonSchemaMapIn` and `getJsonSchemaMapOut`.
pub(crate) fn params_schema(params: &[&ParamDef], schemas: &mut Schemas<'_>) -> Value {
    let mut properties = IndexMap::default();
    let mut required = Vec::new();
    for param in params {
        if param.required == Required::True {
            required.push(Value::string(&param.name));
        }
        properties.insert(param.name.clone(), Value::Map(param_schema(param, schemas)));
    }
    let mut map = IndexMap::default();
    map.insert("type".to_string(), Value::string("object"));
    map.insert("properties".to_string(), Value::Map(properties));
    if !required.is_empty() {
        map.insert("required".to_string(), Value::List(required));
    }
    Value::Map(map)
}

/// Java's `getJsonSchemaPropMap`: the type and format, the description, the default, the first nested parameter as an
/// array's items or the nested parameters as an object's properties, and otherwise the enumeration ids.
pub(crate) fn param_schema(param: &ParamDef, schemas: &mut Schemas<'_>) -> moqui_lib::object::ValueMap {
    let json_type = json_type(&param.java_type);
    let mut map = IndexMap::default();
    map.insert("type".to_string(), Value::string(json_type));
    if let Some(format) = json_format(&param.java_type) {
        map.insert("format".to_string(), Value::string(format));
    }
    if let Some(description) = param.description.as_deref() {
        map.insert("description".to_string(), Value::string(description));
    }
    if let Some(default) = param.default_value.as_deref().filter(|text| !text.is_empty()) {
        map.insert("default".to_string(), Value::string(default));
    }
    if let Some(default) = param.default_expr.as_deref().filter(|text| !text.is_empty()) {
        map.insert("default".to_string(), Value::string(format!("{{{default}}}")));
    }
    match json_type {
        "array" => {
            if let Some(child) = param.children.first() {
                map.insert("items".to_string(), Value::Map(param_schema(child, schemas)));
            }
        }
        "object" => {
            if !param.children.is_empty() {
                let properties = param
                    .children
                    .iter()
                    .map(|child| (child.name.clone(), Value::Map(param_schema(child, schemas))))
                    .collect();
                map.insert("properties".to_string(), Value::Map(properties));
            }
        }
        _ => {
            if let Some(ids) = parameter_enums(param, schemas) {
                map.insert("enum".to_string(), Value::List(ids));
            }
        }
    }
    map
}

/// Java's `addParameterEnums`. An entity or field that is not defined is logged and the parameter has no `enum`; Java
/// fails the document.
fn parameter_enums(param: &ParamDef, schemas: &mut Schemas<'_>) -> Option<Vec<Value>> {
    let entity_name = param.entity_name.as_deref().filter(|name| !name.is_empty())?;
    let field_name = param.field_name.as_deref().filter(|name| !name.is_empty())?;
    let (Some(facade), Some(enums)) = (schemas.facade, schemas.enums.as_mut()) else {
        return None;
    };
    let found = facade.with_entity(entity_name, |entity, _, _| {
        Ok(entity.has_field(field_name).then(|| enums.of(entity, field_name)))
    });
    match found {
        Ok(Some(ids)) => ids,
        _ => {
            tracing::error!(
                parameter = %param.name,
                "Field {field_name} of entity {entity_name} not found, the parameter has no enum in the OpenAPI"
            );
            None
        }
    }
}

/// The in-parameters of an entity-auto service with no declared ones, from its entity (Java's `EntityDefinition` JSON
/// schema of the REST API): writable fields, including the version of a guarded edit. The primary key is required for an
/// update, a store and a delete (a delete takes only the key), and for a create when the key has more than one field
/// (a single one is sequenced when it is left out). `None` when the entity is not defined.
pub fn entity_auto_schema(facade: &EntityFacade, verb: &str, entity: &str) -> Option<Value> {
    facade
        .with_entity(entity, |definition, _, _| {
            let pk = definition.pk_field_names();
            let key_required = verb != "create" || pk.len() > 1;
            let mut properties = IndexMap::default();
            let mut required = Vec::new();
            for field in &definition.fields {
                let version = field.name == "lastUpdatedStamp";
                if field.is_creation_stamp()
                    || (version && !(definition.optimistic_lock && matches!(verb, "update" | "store")))
                    || (verb == "delete" && !field.is_pk)
                {
                    continue;
                }
                let mut schema = IndexMap::default();
                schema.insert("type".to_string(), Value::string(json_type(&field.java_type)));
                if let Some(format) = json_format(&field.java_type) {
                    schema.insert("format".to_string(), Value::string(format));
                }
                properties.insert(field.name.clone(), Value::Map(schema));
                if (field.is_pk && key_required) || (version && verb == "update") {
                    required.push(Value::string(&field.name));
                }
            }
            let mut map = IndexMap::default();
            map.insert("type".to_string(), Value::string("object"));
            map.insert("properties".to_string(), Value::Map(properties));
            if !required.is_empty() {
                map.insert("required".to_string(), Value::List(required));
            }
            Ok(Value::Map(map))
        })
        .ok()
}

/// Java's `RestApi.getJsonType`, by the class name after the last `.`.
fn json_type(java_type: &str) -> &'static str {
    match java_type.rsplit('.').next().unwrap_or("") {
        "Integer" | "Long" | "Short" | "BigInteger" => "integer",
        "Float" | "Double" | "BigDecimal" => "number",
        "Boolean" => "boolean",
        "List" | "Set" | "Collection" | "EntityList" => "array",
        "Map" | "EntityValue" => "object",
        _ => "string",
    }
}

/// Java's `RestApi.getJsonFormat`.
fn json_format(java_type: &str) -> Option<&'static str> {
    match java_type.rsplit('.').next().unwrap_or("") {
        "Integer" | "Short" => Some("int32"),
        "Long" | "BigInteger" => Some("int64"),
        "Float" => Some("float"),
        "Double" => Some("double"),
        "Date" => Some("date"),
        "Timestamp" => Some("date-time"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "rest_tests.rs"]
mod tests;
