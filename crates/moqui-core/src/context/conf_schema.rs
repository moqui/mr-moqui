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

//! The schema of the merged conf (plans/archive/Conf-Paths.md §2): a tree of units by element name, each with how its
//! elements are told apart (its key), its class, the attributes whose class differs, and its child units. The merge
//! keys repeated elements by it, an environment name or selector finds an element by it ([`keying`]), and the conf
//! reload (plans/archive/Component-Deploy.md, Phase 1) reads what each part takes to change on a running server: read
//! on each use (live), built from the conf by a hook (apply), or read once at boot (restart). What no unit names is
//! part of its parent unit; at the top, an element no unit names needs a restart, so an element added to the conf
//! without a catalog entry is never reported as live.

pub use moqui_lib::node::path::Keying as Key;

/// How a change to a unit of the conf takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Read on each use: the change is in effect once the conf is replaced.
    Live,
    /// Built from the conf: the group's hook builds it again after the conf is replaced.
    Apply(Group),
    /// Read once at boot: the change waits for a restart. The reason says what reads it.
    Restart(&'static str),
}

impl Class {
    /// The class as a word: `live`, `apply` or `restart`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Apply(_) => "apply",
            Self::Restart(_) => "restart",
        }
    }
}

/// The state a hook builds again after a conf reload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// The screen facade's render modes, mounts and settings, and the definitions built with them.
    Screens,
    /// State the factory builds from the conf on first use ([`crate::context::ExecutionContextFactory::conf_derived`]):
    /// the root screens, the token routes, the template renderers, and the webapp's servlets, filters, listeners and
    /// actions. Built again on first use after the reload.
    Derived,
    /// The `cache` entries: a new one is made; a changed one waits for a restart.
    Caches,
    /// The webapp's `web-protection` rules, which the host's guard takes in place, keeping its counters.
    WebProtection,
    /// The listeners' settings (plans/archive/Runtime-Config.md §3.2): the host's hook queues a reconcile of its listener
    /// registry, which starts, stops or binds again what changed. A listener's attributes join it in the phase that
    /// makes that listener live; until then they are restart-class.
    Listeners,
    /// The switches of the services carried on the web listeners (plans/archive/Runtime-Config.md §3.8): each route reads its
    /// switch on each request, and the host's hook ends the open sockets and streams of one turned off.
    Routes,
}

impl Group {
    /// The group as a name, for the report.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Screens => "screens",
            Self::Derived => "derived",
            Self::Caches => "caches",
            Self::WebProtection => "web-protection",
            Self::Listeners => "listeners",
            Self::Routes => "routes",
        }
    }
}

/// A secret attribute: kept as given, or generated when the conf leaves it at `CHANGEME` (plans/archive/Conf-Paths.md §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secret {
    /// Never logged or shown, and null to scripts.
    Kept,
    /// As [`Secret::Kept`], and a value ending in `CHANGEME` at boot is replaced by 32 random bytes kept in
    /// `runtime/.env` under the attribute's environment name.
    Generated,
}

/// A unit of the conf: an element name, how its elements are told apart, its class, the attributes whose class
/// differs from it, and its child units.
#[derive(Clone, Copy, Debug)]
pub struct Unit {
    pub name: &'static str,
    pub key: Key,
    pub class: Class,
    pub attrs: &'static [(&'static str, Class)],
    /// The attributes that hold a secret.
    pub secrets: &'static [(&'static str, Secret)],
    pub children: &'static [Unit],
}

impl Unit {
    const fn new(name: &'static str, key: Key, class: Class) -> Self {
        Self {
            name,
            key,
            class,
            attrs: &[],
            secrets: &[],
            children: &[],
        }
    }

    const fn attrs(mut self, attrs: &'static [(&'static str, Class)]) -> Self {
        self.attrs = attrs;
        self
    }

    const fn secrets(mut self, secrets: &'static [(&'static str, Secret)]) -> Self {
        self.secrets = secrets;
        self
    }

    const fn children(mut self, children: &'static [Unit]) -> Self {
        self.children = children;
        self
    }

    /// The class of a change to `attr` of this unit's element.
    #[must_use]
    pub fn attr_class(&self, attr: &str) -> Class {
        self.attrs
            .iter()
            .find(|(name, _)| *name == attr)
            .map_or(self.class, |(_, class)| *class)
    }
}

const fn single(name: &'static str, class: Class) -> Unit {
    Unit::new(name, Key::Single, class)
}

const fn keyed(name: &'static str, key: &'static [&'static str], class: Class) -> Unit {
    Unit::new(name, Key::By(key), class)
}

const fn sequence(name: &'static str, class: Class) -> Unit {
    Unit::new(name, Key::Sequence, class)
}

const BOOT: Class = Class::Restart("read once at boot");
const LISTENER: Class = Class::Restart("a listener, worker pool or background loop reads it when it starts");
const NEXT_START: Class = Class::Restart("runs at the next start");
const SCREENS: Class = Class::Apply(Group::Screens);
const DERIVED: Class = Class::Apply(Group::Derived);
const TELEMETRY: Class =
    Class::Restart("read once at boot; Monitor › Settings changes its levels and rates for a while");
const WEB_PROTECTION: Class = Class::Apply(Group::WebProtection);
/// A live listener's switch, port or address: the host's registry starts, stops or binds it again (plans/archive/Runtime-Config.md
/// §3.1).
const LISTENERS: Class = Class::Apply(Group::Listeners);
/// A switch of a service carried on the web listeners: its routes read it on each request, and the host's hook ends the
/// open sockets of one turned off (plans/archive/Runtime-Config.md §3.8, RC9).
const ROUTES: Class = Class::Apply(Group::Routes);
const LLM: Class = Class::Restart("the agent runtime is built at boot");
const DATABASES: Class = Class::Restart("the database dialects are read when the entity facade is opened");
const EDGE: Class = Class::Restart("the edge link starts at boot");

/// The class of an element at the top of the conf that no unit names.
pub const UNKNOWN: Class = Class::Restart("not known to the conf reload");

/// A top-level element no unit names, a component's own settings (plans/archive/Conf-Paths.md §6.27): live, as its readers
/// read the conf on each use (`ec.factory.getConfValue`).
pub const COMPONENT: Class = Class::Live;

/// The units of the conf, by the top-level element. The classes follow what reads each setting; a setting is live
/// only where its reader reads the conf on each use.
pub static CATALOG: &[Unit] = &[
    single(
        "tools",
        Class::Restart("the tool factories and the worker and request pools start at boot"),
    )
    // read on each use: the audit's days at its purge, the external databases' address rule at each pool, the demo
    // data's confirmation at each load
    .attrs(&[
        ("database-audit-days", Class::Live),
        ("demo-data-confirmed", Class::Live),
        ("external-database-private-network", Class::Live),
    ])
    .children(&[keyed(
        "tool-factory",
        &["class"],
        Class::Restart("tool factories start at boot"),
    )]),
    single("cache-list", BOOT).children(&[keyed("cache", &["name"], Class::Apply(Group::Caches))]),
    single(
        "telemetry",
        Class::Restart("read once at boot; Monitor › Settings changes its levels and rates for a while"),
    )
    .children(&[
        keyed("artifact", &["type"], TELEMETRY),
        keyed("metric", &["name"], TELEMETRY),
        single("operations", TELEMETRY).children(&[keyed("operation", &["service"], TELEMETRY)]),
        // read on each post (moqui-report browser.rs)
        single("browser", Class::Live),
        // client telemetry (telemetry/client.rs): the level on each batch and each page's settings, the declared events
        // built again from the conf on the first batch after a reload
        single("client", Class::Live).children(&[keyed("event", &["name"], Class::Live)]),
        // where no browser reports anything (telemetry/private_path.rs): built again from the conf on the first record or
        // page after a reload
        keyed("private-path", &["path"], Class::Live),
        // read by each detection pass (moqui-report regression/mod.rs)
        single("regressions", Class::Live),
        // the cases dataset's entities, read by each index of it (moqui-report business.rs)
        single("cases", Class::Live).children(&[keyed("case", &["entity"], Class::Live)]),
        // the OTLP receiver's switches, read on each request over HTTP and gRPC, which the gRPC listener's entry also
        // reads to open its own port while a service is on (plans/archive/Runtime-Config.md §3.8, RC9); its shedding
        // settings are read on each 1s tick; the rest is read once
        single("receiver", TELEMETRY).attrs(&[
            ("enabled", LISTENERS),
            ("grpc-enabled", LISTENERS),
            ("shed-mode", Class::Live),
            ("shed-cpu-trip", Class::Live),
            ("shed-cpu-release", Class::Live),
            ("shed-queue-trip", Class::Live),
            ("shed-queue-release", Class::Live),
            ("shed-step-seconds", Class::Live),
            ("shed-retry-after", Class::Live),
        ]),
    ]),
    // only read at boot for deprecation warnings
    single("server-stats", Class::Live).children(&[keyed("artifact-stats", &["type", "sub-type"], Class::Live)]),
    single("webapp-list", BOOT).children(&[keyed("webapp", &["name"], Class::Live)
        .attrs(&[
            ("http-port", LISTENER),
            // the web listeners' switches, ports and addresses, which the listener registry applies while the server
            // runs (plans/archive/Runtime-Config.md §3.3, RC2)
            ("http-listen-enabled", LISTENERS),
            ("http-listen-port", LISTENERS),
            ("https-listen-enabled", LISTENERS),
            ("https-listen-port", LISTENERS),
            ("http-bind", LISTENERS),
            ("grpc-listen-enabled", LISTENERS),
            ("grpc-listen-port", LISTENERS),
            ("grpc-listen-bind", LISTENERS),
            ("https-port", LISTENER),
            ("https-enabled", LISTENER),
            ("client-ip-header", BOOT),
            ("trusted-proxies", BOOT),
            ("transfer-workers", LISTENER),
        ])
        .children(&[
            keyed("root-screen", &["host"], DERIVED),
            keyed("error-screen", &["error"], Class::Live),
            keyed("token-route", &["name"], DERIVED),
            keyed("token-path", &["pattern"], DERIVED),
            keyed("public-site", &["host"], Class::Live),
            single("first-hit-in-visit", DERIVED),
            single("after-request", DERIVED),
            single("before-request", DERIVED),
            single("after-login", DERIVED),
            single("before-logout", DERIVED),
            single("after-startup", NEXT_START),
            single("before-shutdown", DERIVED),
            keyed("filter", &["name"], DERIVED).children(&[
                keyed("init-param", &["name"], DERIVED),
                sequence("url-pattern", DERIVED),
                sequence("dispatcher", DERIVED),
            ]),
            keyed("listener", &["class"], DERIVED),
            keyed("servlet", &["name"], DERIVED).children(&[
                keyed("init-param", &["name"], DERIVED),
                sequence("url-pattern", DERIVED),
            ]),
            single("session-config", Class::Live)
                .attrs(&[("flush", BOOT), ("max", BOOT), ("cookie-key", BOOT)])
                .secrets(&[("cookie-key", Secret::Generated)]),
            // the sockets' switches: each route is mounted always and reads its switch on each request; the timeout is
            // read as each socket opens (plans/archive/Runtime-Config.md §3.8, RC9)
            // and the rooms' switch and limits are read as each frame arrives and at each turn (notws/room.rs)
            keyed("endpoint", &["path"], ROUTES).attrs(&[
                ("timeout", Class::Live),
                ("rooms", Class::Live),
                ("rooms-open", Class::Live),
                ("room-people", Class::Live),
                ("room-frame-bytes", Class::Live),
                ("room-moves-per-second", Class::Live),
                ("room-voices", Class::Live),
                ("room-voice-people", Class::Live),
                ("room-voice-lines", Class::Live),
            ]),
            keyed("response-header", &["type", "name"], Class::Live),
            // the listener's limits are read when it starts
            single("web-protection", WEB_PROTECTION).children(&[
                single("connections", LISTENER),
                single("requests", LISTENER),
                single("overload", WEB_PROTECTION),
                single("load-shedding", WEB_PROTECTION),
                keyed("rate-limit", &["name"], WEB_PROTECTION),
                keyed("ban", &["name"], WEB_PROTECTION),
                keyed("client-rule", &["name"], WEB_PROTECTION),
                keyed("path-rule", &["name"], WEB_PROTECTION),
                keyed("user-agent-rule", &["name"], WEB_PROTECTION),
            ]),
        ])]),
    single("artifact-execution-facade", Class::Live).children(&[keyed("artifact-execution", &["type"], Class::Live)]),
    single("user-facade", Class::Live).children(&[
        single("password", Class::Live),
        single("login-key", Class::Live),
        single("login", Class::Live).secrets(&[("initial-admin-secret", Secret::Kept)]),
        single("factor-recovery", Class::Live),
        single("account-notices", Class::Live),
        single("authz", Class::Live).children(&[
            keyed("sealed-permission", &["name"], Class::Live),
            keyed("privileged-group", &["name"], Class::Live),
            keyed("recent-auth-job", &["name"], Class::Live),
            keyed("own-preference", &["name"], Class::Live),
        ]),
    ]),
    single(
        "transaction-facade",
        Class::Restart("the transaction managers are set up at boot"),
    ),
    single("resource-facade", Class::Live)
        .attrs(&[
            ("script-recheck", Class::Restart("read once")),
            ("script-heap-cap-mib", Class::Restart("read once")),
        ])
        .children(&[
            keyed(
                "resource-reference",
                &["scheme"],
                Class::Restart("resource providers are installed at boot"),
            ),
            keyed("template-renderer", &["extension"], DERIVED),
            keyed("script-runner", &["extension"], Class::Live),
            // a drive's share link limits (FileServices download#PublicShare, upload#PublicShare; SEC-BOS-83)
            single("drive-share", Class::Live),
            single("document-reader", Class::Live),
            // each user's rich-text image limits (ResourceServices upload#RichTextImage; SEC-CLI-92)
            single("rich-text-images", Class::Live),
            // the scan of files people give the server (resource::malware)
            single("malware-scan", Class::Live),
            // what is asked of each file as it arrives (resource::arrival)
            single("uploads", Class::Live),
            // the limits of files that arrive in parts (resource::upload)
            single("upload-parts", Class::Live),
            // whether a stranger's file is read by a process of its own (moqui_core::apart)
            single("parsers", Class::Live),
            // the folders that disk:// locations are in (resource::disk), read again after a reload
            keyed("disk-root", &["name"], Class::Live),
            // server-side object storage profiles (org.moqui.storage.ObjectStoreServices)
            keyed("object-store", &["name"], Class::Live)
                .secrets(&[("access-key", Secret::Kept), ("secret-key", Secret::Kept)]),
        ]),
    single("screen-facade", SCREENS)
        // read at each list's draw (sri::forms warn_unpaged_rows)
        .attrs(&[("list-warn-rows", Class::Live)])
        .children(&[
            keyed("screen-text-output", &["type"], SCREENS),
            keyed("screen-output", &["type"], SCREENS),
            keyed("screen", &["location"], SCREENS).children(&[keyed("subscreens-item", &["name"], SCREENS)]),
            single("pdf", Class::Live),
            keyed("custom-field-record", &["type"], SCREENS),
        ]),
    single(
        "service-facade",
        Class::Restart("the job pools and the scheduler start at boot"),
    )
    .children(&[
        keyed("service-location", &["name"], Class::Live),
        keyed(
            "service-type",
            &["name"],
            Class::Restart("service runners are bound at boot"),
        ),
        keyed("service-file", &["location"], Class::Live),
        keyed("startup-service", &["name"], NEXT_START),
        single("thread-pool", BOOT).children(&[keyed("run-from-pool", &["name"], BOOT)]),
        sequence("jms-service", Class::Live),
    ]),
    single(
        "search-facade",
        Class::Restart("the search backend is attached at boot"),
    )
    // read at each search
    .attrs(&[
        ("query-timeout-seconds", Class::Live),
        ("query-max-clauses", Class::Live),
    ])
    .children(&[
        single("semantic", Class::Restart("the search embedder is attached at boot")),
        single("cluster", Class::Restart("the search backend is attached at boot"))
            .secrets(&[("password", Secret::Kept)]),
    ]),
    single("llm-facade", LLM).children(&[
        keyed("endpoint", &["id"], LLM)
            .secrets(&[("api-key", Secret::Kept)])
            .children(&[keyed("header", &["name"], LLM)]),
        keyed("model", &["id"], LLM).children(&[keyed("reasoning", &["level"], LLM)]),
        keyed("bind", &["feature"], LLM),
        keyed("data-entity", &["package", "entity"], LLM),
        keyed("user-facts", &["service"], LLM),
        keyed("constitution-provider", &["service"], LLM),
        keyed("ai-task", &["name"], LLM),
        // the MCP and A2A servers' and the gateway's switches, which their routes read on each request
        // (plans/archive/Runtime-Config.md §3.8, RC9); the rest of each is read when the agent runtime is built
        // OAuth for it, read on each request to its routes and its consent page
        single("mcp", LLM)
            .attrs(&[
                ("server-enabled", ROUTES),
                ("oauth-enabled", Class::Live),
                ("oauth-access-minutes", Class::Live),
                ("oauth-refresh-days", Class::Live),
                ("oauth-code-seconds", Class::Live),
                ("oauth-registration", Class::Live),
                ("oauth-redirect-hosts", Class::Live),
                ("oauth-require-dpop", Class::Live),
                ("oauth-require-client-key", Class::Live),
                // a remote chat member's turn, read as each turn starts and each call checks it
                ("turn-minutes", Class::Live),
                ("turn-replies", Class::Live),
            ])
            .secrets(&[("request-state-key", Secret::Kept)]),
        single("a2a", LLM).attrs(&[("enabled", ROUTES), ("allow-origins", Class::Live)]),
        single("auto-approve", LLM),
        // read by clean#AgentData each time it runs
        single("retention", LLM).attrs(&[
            ("run-days", Class::Live),
            ("conversation-days", Class::Live),
            ("private-days", Class::Live),
        ]),
        // read at each question of an account from outside (moqui_llm::outside)
        single("outside-answers", LLM).attrs(&[
            ("enabled", Class::Live),
            ("sources-service", Class::Live),
            ("brief", Class::Live),
            ("remote-origin", Class::Live),
            ("user-per-minute", Class::Live),
            ("user-daily", Class::Live),
            ("site-daily", Class::Live),
            ("max-concurrent", Class::Live),
        ]),
        // read by the watch tool and its keeper each time
        single("agent-watch", LLM).attrs(&[
            ("enabled", Class::Live),
            ("quiet-seconds", Class::Live),
            ("longest-quiet-seconds", Class::Live),
            ("hours", Class::Live),
            ("max-hours", Class::Live),
            ("max-per-user", Class::Live),
            ("wakes-per-hour", Class::Live),
            ("wakes-per-day", Class::Live),
            ("wakes-unattended", Class::Live),
        ]),
        single("self-audit", LLM).attrs(&[
            ("days", Class::Live),
            ("issue-url", Class::Live),
            ("security-address", Class::Live),
        ]),
        single("constitution", LLM).attrs(&[("compact-below-tokens", Class::Live)]),
        single("gateway", LLM).attrs(&[("enabled", ROUTES)]),
    ]),
    // the built-in engine, started with the agent runtime from these settings (plans/archive/Machine-Learning.md
    // §2.1.4), in its helper process (ml@helper, ml@helper-idle-exit-minutes; plans/archive/ML-Helper.md §2.1)
    single("ml", Class::Restart("the built-in engine is started at boot")),
    // media processing (plans/archive/Media.md §2.3): read at each job, the helpers started again when what they run with
    // changed; an admin's presets by name, read from the conf (never from a request) and sent in each helper's hello
    single("media", Class::Live).children(&[
        keyed("preset", &["name"], Class::Live),
        // the store of derived pictures (service::derived)
        single("derived-pictures", Class::Live),
        // the store of copies without metadata (moqui-host's media::plain)
        single("plain-copies", Class::Live),
        // the limits of e-books (service::book)
        single("books", Class::Live),
    ]),
    single("entity-facade", Class::Restart("the entity facade is opened at boot"))
        // csv-formula-guard: read for each CSV that is given
        .attrs(&[
            ("csv-formula-guard", Class::Live),
            ("sync-account-identity", Class::Live),
        ])
        .secrets(&[("crypt-pass", Secret::Generated), ("crypt-pass-old", Secret::Kept)])
        .children(&[
            keyed(
                "datasource",
                &["group-name"],
                Class::Restart("datasources connect at boot"),
            )
            .secrets(&[("password", Secret::Kept)]),
            single("server-jndi", BOOT),
            sequence("decrypt-alt", Class::Restart("the entity facade is opened at boot")),
            sequence(
                "load-entity",
                Class::Restart("the entity model reads them when it is opened"),
            ),
            sequence("load-data", Class::Live),
            // the facade takes them again when the conf is replaced (docs/logic/Entity-Watch.md)
            single("entity-watch", Class::Live),
            // how type="vector" entity fields are embedded (docs/data/Vector-Search.md)
            keyed(
                "embedding-profile",
                &["name"],
                Class::Restart("the vector columns and their embedders are set up at boot"),
            ),
        ]),
    single(
        "database-list",
        Class::Restart("the database dialects are read when the entity facade is opened"),
    )
    .children(&[
        keyed("dictionary-type", &["type"], DATABASES),
        keyed("database", &["name"], DATABASES).children(&[keyed("database-type", &["type"], DATABASES)]),
    ]),
    // the conf tunnel ports and their hosts, which the listener registry's "Edge tunnels" entry opens, closes and moves
    // while the server runs (plans/archive/Runtime-Config.md RC8); the EdgePort rows' ports bind again on a changed host within
    // seconds, smtp-tunnel-host's alone with no entry of the registry
    single("edge", EDGE)
        .attrs(&[
            ("ssh-tunnel-port", LISTENERS),
            ("ssh-tunnel-host", LISTENERS),
            ("xmpp-port", LISTENERS),
            ("xmpp-tls-port", LISTENERS),
            ("xmpp-host", LISTENERS),
            // the paired nodes' XMPP federation (plans/archive/JMP-Chat.md J4)
            ("xmpp-s2s-port", LISTENERS),
            ("xmpp-s2s-host", LISTENERS),
            ("smtp-tunnel-host", Class::Live),
            // the MX host of the offer behind a front node (plans/archive/Edge-Node2.md E19), read at each offer
            ("mx-host", Class::Live),
            // the addresses a member's mail leaves from, which it writes on its ClusterMember row at start (E19)
            (
                "mail-addresses",
                Class::Restart("a cluster member writes it on its row at start"),
            ),
        ])
        .secrets(&[("link-key", Secret::Generated)])
        .children(&[
            // the pairings, written by pairing and the wizard and read at once (conf_env::keep_in_env)
            single("node", Class::Live).secrets(&[("key", Secret::Kept)]),
            single("front-node", Class::Live).secrets(&[("key", Secret::Kept)]),
            keyed("delegate", &["service"], EDGE),
            keyed("queue-kind", &["name"], EDGE),
            keyed("replicate", &["set"], EDGE).children(&[keyed("entity", &["name"], EDGE)]),
        ]),
    // read at boot: which components load, the node's role, the server's locale and time zone
    single(
        "instance",
        Class::Restart("the purpose, role, locale and time zone are read at boot"),
    ),
    // the seal's gate runs before the factory is built (plans/archive/Sealed-Secrets.md §3.3); the method seal.json records wins
    single(
        "seal",
        Class::Restart("the seal is opened at start, and its method is fixed at init"),
    )
    // the rotation policy, read at each view of the Keys screen, and whether the daily job acts on it, read at each run; the
    // decrypt log's retention, read at each purge
    .attrs(&[
        ("key-rotation-days", Class::Live),
        ("rotate-due-keys", Class::Live),
        ("secret-access-retention-days", Class::Live),
    ]),
    single("acme", Class::Live).secrets(&[("account-key", Secret::Generated)]),
    single("client-sync", Class::Live),
    // the hosts the server's pages may reach through a client app, read at each client config, and the oldest app taken,
    // read at each request of one
    single("client-pages", Class::Live),
    // the apps' LAN path (plans/archive/Chat-Mesh.md §4.8): its switch and DNS-SD's are read when the HTTPS listener
    // starts; the addresses announced at each client config
    single(
        "client-lan",
        Class::Restart("the LAN certificate and the DNS-SD responder start with the HTTPS listener"),
    )
    .attrs(&[("addresses", Class::Live)]),
    single("board", Class::Live),
    single("chat", Class::Live)
        .secrets(&[("store-key-secret", Secret::Generated)])
        .children(&[single("stickers", Class::Live), single("mesh", Class::Live)]),
    single("load-runner", Class::Live),
    // Maps (plans/archive/Maps.md §4.2): read on each request, import and viewport query; the offline packages' caps and
    // how long their files are kept (package-max-bytes, package-user-max-bytes, package-concurrent-builds,
    // package-keep-days: plans/archive/Maps-Offline.md)
    single("maps", Class::Live),
    // shared live location (plans/archive/Location-Sharing.md §3.1): read at each share, report and clean
    single("location", Class::Live),
    // call media's switch and bind, and the TURN server's switch, ports, addresses, relay range and secret, which the
    // listener registry starts, stops or starts again, and TURN's relay peers and caps, which it applies to the running
    // server (plans/archive/Runtime-Config.md RC8); cascading is read by the call services at each bind, the credential hours
    // and the external servers at each ICE servers asked for
    single("media-server", LISTENER)
        .attrs(&[
            ("enabled", LISTENERS),
            ("port", LISTENERS),
            ("host", LISTENERS),
            ("tcp-port", LISTENERS),
            ("public-address", LISTENERS),
            ("cascade-enabled", Class::Live),
        ])
        .children(&[single("turn-server", LISTENER)
            .attrs(&[
                ("enabled", LISTENERS),
                ("port", LISTENERS),
                ("tls-port", LISTENERS),
                ("tls443-host", LISTENERS),
                ("host", LISTENERS),
                ("public-host", LISTENERS),
                ("relay-ports", LISTENERS),
                ("auth-secret", LISTENERS),
                ("max-allocations", LISTENERS),
                ("max-kbps", LISTENERS),
                ("allowed-peers", LISTENERS),
                ("credential-hours", Class::Live),
                ("external-urls", Class::Live),
            ])
            .secrets(&[("auth-secret", Secret::Generated)])]),
    single("calls", Class::Live).children(&[
        single("queue", Class::Live),
        single("recording", Class::Live),
        single("captions", Class::Live),
        // a transcript a host keeps of a call: its notice and consent (plans/archive/Machine-Learning.md §2.9)
        single("transcript", Class::Live),
        // Assist in calls: the phone's notice that Assist listens (plans/archive/Machine-Learning.md §2.8)
        single("assist", Class::Live),
        // the agent bridge of voice agents in calls (docs/interfaces/Call-Agent.md)
        single("agent", Class::Live).secrets(&[("token", Secret::Kept)]),
        // the Assist presenter's browser workers (plans/archive/Assist-Presenter.md §2.2)
        single("presenter", Class::Live).secrets(&[("token", Secret::Kept)]),
    ]),
    single("voicemail", Class::Live),
    // the settings of basic-comms and demo, set in their MoquiConf.xml (plans/archive/Conf-Paths.md §6.27)
    single("comms", Class::Live),
    single("demo", Class::Live),
    // Agent Code's node settings, set in its MoquiConf.xml (plans/agent-code/10-Web-UI.md §9.5)
    single("agent-code", Class::Live),
    single("pass-authority", Class::Live)
        .attrs(&[("grpc-enabled", LISTENER), ("grpc-insecure", LISTENER)])
        .children(&[keyed("client", &["id"], Class::Live).secrets(&[("secret", Secret::Kept)])]),
    single("database-backup", Class::Live).secrets(&[("alert-webhook", Secret::Kept)]),
    // the SIP engine's settings, each taken by its user agent at its start, so the listener registry starts the engine
    // again for a change of any (plans/archive/Runtime-Config.md RC8); a local node's caps on its edge node's blocks and alerts
    // are read by the voice services at each report; the STUN server is read at each Jingle call's start
    single("sip-server", LISTENER)
        .attrs(&[
            ("enabled", LISTENERS),
            ("port", LISTENERS),
            ("host", LISTENERS),
            ("tls-port", LISTENERS),
            ("tls-host", LISTENERS),
            ("tls-ca-file", LISTENERS),
            ("rtp-ports", LISTENERS),
            ("rtp-host", LISTENERS),
            ("public-address", LISTENERS),
            ("domain", LISTENERS),
            ("md5-digest", LISTENERS),
            ("stun-server", Class::Live),
        ])
        .children(&[
            single("limits", LISTENER).attrs(&[
                ("request-rate", LISTENERS),
                ("request-burst", LISTENERS),
                ("max-transactions", LISTENERS),
                ("max-connections", LISTENERS),
                ("max-connections-per-source", LISTENERS),
                ("max-connections-per-unknown-source", LISTENERS),
                ("max-unknown-connections", LISTENERS),
                ("unauthenticated-seconds", LISTENERS),
                ("edge-blocks-per-hour", Class::Live),
                ("edge-alerts-per-hour", Class::Live),
            ]),
            single("registrar", LISTENERS),
        ]),
    // the XMPP server's switch, domain and client ports, which the listener registry starts, stops or starts again with
    // a new node, and its limits, timeouts, TURN switch, decoy key and upload base and size, which it applies to the
    // next session (plans/archive/Runtime-Config.md RC8); the PEP, block, push and TURN caps are read by its services at each
    // call; websocket-enabled is the switch of /xmpp-websocket, read on each request of it (RC9); the s2s settings are
    // what a node is started for, so a change of one starts it again (plans/archive/JMP-Chat.md §4.2)
    single("xmpp-server", LISTENER)
        .attrs(&[
            ("enabled", LISTENERS),
            ("domain", LISTENERS),
            ("rooms-domain", LISTENERS),
            ("upload-domain", LISTENERS),
            ("port", LISTENERS),
            ("host", LISTENERS),
            ("tls-port", LISTENERS),
            ("tls-host", LISTENERS),
            ("resume-seconds", LISTENERS),
            ("fast-token-days", LISTENERS),
            ("turn-enabled", LISTENERS),
            ("routed-rate", LISTENERS),
            ("routed-burst", LISTENERS),
            ("scram-decoy-key", LISTENERS),
            ("s2s-enabled", LISTENERS),
            ("s2s-port", LISTENERS),
            ("s2s-host", LISTENERS),
            ("dialback-secret", LISTENERS),
            ("s2s-rate", LISTENERS),
            ("s2s-burst", LISTENERS),
            ("s2s-max-domains", LISTENERS),
            ("s2s-idle-seconds", LISTENERS),
            ("s2s-allow-internal", LISTENERS),
            ("s2s-ca-file", LISTENERS),
            ("s2s-require-valid-certs", LISTENERS),
            ("s2s-hosts", LISTENERS),
            ("s2s-through-edge", LISTENERS),
            ("pep-max-bytes", Class::Live),
            ("block-max-jids", Class::Live),
            ("push-max-registrations", Class::Live),
            ("turn-per-hour", Class::Live),
            ("websocket-enabled", ROUTES),
        ])
        .secrets(&[
            ("scram-decoy-key", Secret::Generated),
            ("dialback-secret", Secret::Generated),
        ])
        .children(&[single("upload", Class::Live)
            .attrs(&[("url", LISTENERS), ("max-bytes", LISTENERS)])
            .secrets(&[("secret", Secret::Generated)])]),
    // the TLS pair is made together at boot (conf_env::generate_secrets), not as two random values; the cluster port's
    // switch, port and address the listener registry applies while the server runs, and a member that is alone reads
    // lone-check-seconds before each read of the member table (plans/archive/Runtime-Config.md §3.5, RC6)
    single("cluster-member", BOOT)
        .attrs(&[
            ("listen", LISTENERS),
            ("https-port", LISTENERS),
            ("bind-address", LISTENERS),
            ("lone-check-seconds", Class::Live),
        ])
        .secrets(&[("tls-cert", Secret::Kept), ("tls-key", Secret::Kept)]),
    single("push", Class::Live).children(&[
        single("web", Class::Live).secrets(&[("vapid-key", Secret::Generated)]),
        single("fcm", Class::Live).secrets(&[("service-account", Secret::Kept)]),
    ]),
    // the webhooks' switch, read on each request of their routes (plans/archive/Runtime-Config.md §3.8, RC9)
    single("channels", Class::Live)
        .attrs(&[("webhooks-enabled", ROUTES)])
        .secrets(&[("media-key", Secret::Generated)])
        .children(&[single("edge-limits", Class::Live)]),
    single("email-client", Class::Live)
        .attrs(&[("idle-enabled", LISTENER)])
        .children(&[keyed("oauth-provider", &["id"], Class::Live).secrets(&[("client-secret", Secret::Kept)])]),
    // the SSH server's switch, address, access, limits and sub-service flags, which the listener registry applies
    // while the server runs (plans/archive/Runtime-Config.md §3.4, RC3); the host key is read again at each bind, the SFTP root
    // at the first start
    single("ssh-server", LISTENER)
        .attrs(&[
            ("enabled", LISTENERS),
            ("port", LISTENERS),
            ("host", LISTENERS),
            ("access", LISTENERS),
            ("max-sessions", LISTENERS),
            ("max-sessions-per-user", LISTENERS),
            ("max-sessions-per-source", LISTENERS),
            ("max-dialog-sessions", LISTENERS),
            ("max-dialog-sessions-per-source", LISTENERS),
            ("sftp-max-file", LISTENERS),
            ("git-password-auth", LISTENERS),
            ("git-any-account", LISTENERS),
            ("tui-enabled", LISTENERS),
            ("sftp-enabled", LISTENERS),
            ("git-enabled", LISTENERS),
            ("shell-enabled", LISTENERS),
        ])
        .secrets(&[("host-key", Secret::Generated), ("host-key-next", Secret::Kept)]),
    single("terminal", Class::Live)
        .secrets(&[("token-key", Secret::Generated)])
        .children(&[keyed("host-profile", &["name"], Class::Live)]),
    // git over HTTP's switch is read on each request of /git/ (plans/archive/Runtime-Config.md §3.8, RC9)
    single("git-server", Class::Live)
        .attrs(&[
            ("max-concurrent", LISTENER),
            ("max-queued", LISTENER),
            ("http-enabled", ROUTES),
        ])
        .secrets(&[
            ("lfs-token-key", Secret::Generated),
            ("lfs-token-key-previous", Secret::Kept),
        ]),
    // the CI runner REST's switch is read on each request of /ci/runner/ (plans/archive/Runtime-Config.md §3.8, RC11)
    single("git-ci", Class::Live).attrs(&[("runner-enabled", ROUTES)]),
    // SFTP to the drives is the SSH server's to apply (plans/archive/Runtime-Config.md §3.4); the DAV server's switch is read
    // on each request of its routes (§3.8, RC9)
    single("dav-server", Class::Live).attrs(&[("sftp-drives", LISTENERS), ("enabled", ROUTES)]),
    // the SMTP listener's switch, address, protocol and certificate, which the listener registry binds again, and the
    // rest it applies to the next session (plans/archive/Runtime-Config.md RC8); the ARC sealers are read at each message
    single("smtp-server", LISTENERS).attrs(&[("arc-trusted-sealers", Class::Live)]),
    // the MTA's loop starts at boot; the rest is read at each delivery, the DKIM key at each signature
    single("mail-delivery", Class::Live)
        .attrs(&[("mta", LISTENER)])
        .children(&[single("dkim", Class::Live).secrets(&[("key", Secret::Kept), ("key-next", Secret::Kept)])]),
    single(
        "logging",
        Class::Restart("the log writer starts at boot; Monitor › Settings changes its levels for a while"),
    )
    .attrs(&[
        ("request-log", Class::Restart("read once")),
        ("client-address", Class::Restart("read once")),
        ("personal-data", Class::Restart("read once")),
    ]),
    single("report", Class::Live),
    // CalcGrid: slow-ms and max-ms are read at each evaluation (plans/archive/IronCalc-DB2.md CG1.4)
    single("calc", Class::Live),
    single("resource-watch", Class::Live),
    // the artifact index reads index-writers at each write
    single("dev-reload", Class::Restart("the file watcher starts at boot")).attrs(&[("index-writers", Class::Live)]),
    single("dev-aide", Class::Live).attrs(&[("shared", BOOT)]),
    // the gate is read once at start, so a conf editor of a running server does not turn it off or point it at another
    // secret or repository (docs/tools/Component-Deploy.md "The gate")
    single(
        "component-deploy",
        Class::Restart("the gate, its secret and its allow entries are read once at start"),
    )
    .secrets(&[
        ("attestation-secret", Secret::Kept),
        ("attestation-secret-previous", Secret::Kept),
    ]),
    // vaults (plans/archive/Vault-Instances.md §3): read at each call of the vault services
    single("vault", Class::Live).secrets(&[("lease-key", Secret::Generated)]),
    // the manager link (plans/archive/Vault-Instances.md §4.4): read at start, by the sealed gate's dialer and the listener
    single(
        "manage",
        Class::Restart("the manager link is dialed and taken from the start"),
    ),
    // read by the desktop and mobile apps, not the server
    single("client-conf", Class::Live),
    sequence(
        "component-list",
        Class::Restart("components are found at boot; System › Components loads one on a running server"),
    ),
];

/// Whether `name` is a top-level element of the conf schema, which the merge has a rule of its own for; any other is
/// a component's settings element (`conf::merge_component_elements`).
#[must_use]
pub fn is_known_element(name: &str) -> bool {
    CATALOG.iter().any(|unit| unit.name == name)
}

/// The unit of the elements at `path`, the element names from below the root (`["webapp-list", "webapp"]`), or `None`
/// when no unit names them.
#[must_use]
pub fn unit(path: &[&str]) -> Option<&'static Unit> {
    let mut units: &'static [Unit] = CATALOG;
    let mut found = None;
    for name in path {
        let unit = units.iter().find(|unit| unit.name == *name)?;
        found = Some(unit);
        units = unit.children;
    }
    found
}

/// The class of a change to the attribute `attr` of the elements at `path` (the element names from below the root), as
/// the conf reload's diff takes it: the attribute's class in its unit when a unit names the whole path; the class of the
/// nearest unit above an element no unit names, whose content it is; [`COMPONENT`] under a top-level element no unit
/// names (a component's settings); [`UNKNOWN`] for no element at all. What [`super::conf_reload::set`] reports and
/// runs the hooks of (plans/archive/Runtime-Config.md §8.2).
#[must_use]
pub fn attribute_class(path: &[&str], attr: &str) -> Class {
    match nearest_unit(path) {
        Nearest::Whole(unit) => unit.attr_class(attr),
        Nearest::Within(unit) => unit.class,
        Nearest::Component => COMPONENT,
        Nearest::Root => UNKNOWN,
    }
}

/// The class of a change to the element at `path` itself (added, removed, or its other content), as the conf reload's
/// diff takes it: its unit's class, the nearest unit's above when no unit names it, [`COMPONENT`] under a top-level
/// element no unit names, [`UNKNOWN`] for no element at all.
#[must_use]
pub fn element_class(path: &[&str]) -> Class {
    match nearest_unit(path) {
        Nearest::Whole(unit) | Nearest::Within(unit) => unit.class,
        Nearest::Component => COMPONENT,
        Nearest::Root => UNKNOWN,
    }
}

/// The unit the elements at `path` belong to.
enum Nearest {
    /// A unit names the whole path.
    Whole(&'static Unit),
    /// An element on the path no unit names is the content of this unit, the nearest above it.
    Within(&'static Unit),
    /// Under a top-level element no unit names.
    Component,
    /// No element.
    Root,
}

fn nearest_unit(path: &[&str]) -> Nearest {
    let mut units: &'static [Unit] = CATALOG;
    let mut found: Option<&'static Unit> = None;
    for name in path {
        let Some(unit) = units.iter().find(|unit| unit.name == *name) else {
            return found.map_or(Nearest::Component, Nearest::Within);
        };
        found = Some(unit);
        units = unit.children;
    }
    found.map_or(Nearest::Root, Nearest::Whole)
}

/// How the elements at `path` are told apart: their unit's key, or the first of the name ([`Key::Single`]) for an
/// element no unit names. What an environment name or a selector walks by (plans/archive/Conf-Paths.md §1).
#[must_use]
pub fn keying(path: &[&str]) -> Key {
    unit(path).map_or(Key::Single, |unit| unit.key)
}

/// Whether the attribute `attr` of the elements at `path` holds a secret: the schema marks it ([`Unit::secrets`]), or
/// its name says so ([`secret_name`]). Such a value is never logged, is masked wherever the conf is shown, and is null
/// to `ec.factory.getConfValue`.
#[must_use]
pub fn attribute_secret(path: &[&str], attr: &str) -> bool {
    unit(path).is_some_and(|unit| unit.secrets.iter().any(|(name, _)| *name == attr)) || secret_name(attr)
}

/// An attribute that holds a secret by its name: `password`, `jdbc-password`, `crypt-pass`, `api-key`,
/// `lfs-token-key`, `client-secret`.
#[must_use]
pub fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    // the flag that says whether a value is a secret
    if name == "is-secret" {
        return false;
    }
    let secret_words = [
        "password",
        "pass",
        "secret",
        "api-key",
        "token-key",
        "state-key",
        "private-key",
    ];
    secret_words
        .iter()
        .any(|word| name == *word || name.ends_with(&format!("-{word}")))
        || name.contains("token-key")
}

/// The key attributes the merge matches the elements at `path` by: their unit's, so the merge, the conf reload and an
/// environment name pick the same element. `path` names a keyed unit; a test merges every one.
pub(crate) fn merge_keys(path: &[&str]) -> &'static [&'static str] {
    match keying(path) {
        Key::By(attrs) => attrs,
        Key::Single | Key::Sequence => {
            debug_assert!(false, "{} is not a keyed unit of the conf schema", path.join("/"));
            &[]
        }
    }
}

#[cfg(test)]
#[path = "conf_schema_tests.rs"]
mod tests;
