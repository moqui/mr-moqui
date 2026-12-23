# V8 Authorization

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V8 at levels 1 to 3. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V8.1 Authorization Documentation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-8.1.1 | 1 | Documented rules for function and data access | Application | tool: `ArtifactGroup`, `ArtifactAuthz` and `EntityFilterSet` rows, read back by `AccessServices.get#Capabilities`, `get#ScopeRules`, `get#GrantReview` (Attack-Surface-Admin.md "Access"); the framework's own: Attack-Surface-Web.md seed grants, -Admin.md "Privileged groups and sealed permissions" | - (document) |
| v5.0.0-8.1.2 | 2 | Documented rules for field read and write | Application | no field-level authorization record; tools: service `in-parameters`/`out-parameters`, entity `restricted` and `encrypt`, password and identity fields kept out of REST (`moqui-entity/src/entity/sensitive.rs`) | - |
| v5.0.0-8.1.3 | 3 | Context used in access decisions defined | Gap | described in pieces: `ipAllowed`, client rates and loopback in `Attack-Surface-Web.md`, sign-in age in `Recent-Auth.md`, a device's route group and address in `Shared-Devices.md`, the new-device notice in `Attack-Surface-Admin.md`; no one list, and nothing says that time of day, location and device health are not used | - |
| v5.0.0-8.1.4 | 3 | How context changes a decision documented | Gap | in the same files: five minutes then a new sign-in, an address outside the list refused, limits and bans by client; not brought together with thresholds and results, nor with the function, record and field rules | - |

## V8.2 General Authorization Design

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-8.2.1 | 1 | Functions only for explicitly permitted callers | Gap | deny by default: no allow record refuses (`user/authz.rs` `is_permitted`; `artifact-execution@authz-enabled` true for every type); screens and services need a user unless marked; open: SEC-TLS-85 (Service Run reaches the refused entity-auto services), SEC-AI-95 (eval runs any service with authorization off) | - |
| v5.0.0-8.2.2 | 1 | Records only for callers permitted that record | Gap | tools: row filters (`user/filter.rs` `apply_entity_filters`, `EntityFilterSet`) and checks in services; SEC-RTE-81 fixed (a transition's multi call takes a posted row only for a field of the posting form, never for a pinned name); SEC-TLS-84 fixed (a data check refuses the restricted entities and compares no password or encrypted field); SEC-TLS-82 fixed (a dataset lookup reads only by its entity's primary key); SEC-DAT-81 fixed (Marble's search takes the mantle index's types but messages and wiki pages, each under the user's organization limit) | - |
| v5.0.0-8.2.3 | 2 | Fields only for callers permitted that field | Gap | REST drops password fields and identity fields, an `ADMIN`'s too, and `PATCH users/{userId}` is `update#UserAccount` with the sign-in fields an `ADMIN`'s only (`patch#UserAccount`, `entity/sensitive.rs`, `service/rest.rs`; SEC-ADM-81 fixed); open: SEC-DAT-92; SEC-TLS-84 fixed; SEC-TLS-81 fixed (Tools' generic writes refuse identity and password fields) | PassAuthority (mr-mantle) "an operation runs its schema service and a field the schema does not list is the envelope's 422" |
| v5.0.0-8.2.4 | 3 | Access adapts to context at sign-in and during a session | Gap | met: `ipAllowed` at each credential's sign-in (`login.rs` `check_ip_allowed`), sign-in age inside a session (`require#RecentAuth`), client limits where web protection is on; not met: an open session is not checked against `ipAllowed` again (`session.rs` `refresh_from_account`), and a new device only sends a notice | `login_tests.rs` `ip_allowed_on_the_account_or_a_group_refuses_another_client_ip`; the open session: to write: in-process |

## V8.3 Operation Level Authorization

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-8.3.1 | 1 | Authorization decided on the server, not the client | Framework | every screen, transition, service, REST path and entity is checked in the server on the artifact stack (`user/authz.rs` `authorize`, `is_permitted`); the browser holds no rule | FW: V8Authorization "v5.0.0-8.3.1: a user who may view Tools is refused the SQL Runner on direct request"; V8Authorization "v5.0.0-8.3.1: a user who may view Tools is refused a service run posted directly"; V8Authorization "v5.0.0-8.3.1: a user who may view Tools is refused a data snapshot download"; V8Authorization "v5.0.0-8.3.1: a method-override header is authorized as the action it names (#action)"; PASS: PassAuthority (mr-mantle) "a delegation needs a registered client and a good credential, and a write needs a session or a delegation" |
| v5.0.0-8.3.2 | 3 | Access changes take effect at once | Gap | met: each request starts with no kept checks and reads the account again, permissions are read live, a membership change moves the kept groups at once, SSH reads its permissions again at each request; not met: work already under way keeps its artifact checks until its login ends (`authz.rs` `with_cache`, `Across::Login`, as Java), and an open host terminal is rechecked for its sign-in only (`termws.rs` `still_signed_in`; likely) | AdminAccessServices (framework) "a membership change is seen at once by the session it changes"; the open context: to write: in-process |
| v5.0.0-8.3.3 | 3 | Access follows the original user, not the service between | Framework | queued and deferred work runs as the user who asked and proves its grant again (`service/queued_authz.rs` `Proof`), agent runs, MCP calls and terminal sessions log in as their user (`run/step.rs` `login`), a job as its run-as user; a service that turns authorization off answers for its own check (8.2.2) | `inline_tests.rs` `a_deferred_call_rechecks_the_grant_it_inherited`, `an_async_call_the_caller_may_not_run_is_refused_before_it_is_queued` (in-process) |

## V8.4 Other Authorization Considerations

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-8.4.1 | 2 | One tenant cannot act on another tenant | Application | the framework knows no organization; tool: `EntityFilterSet` filters on the user's or active organization (`user/filter.rs`); open in the tool: SEC-DAT-88, SEC-TLS-94 | - |
| v5.0.0-8.4.2 | 3 | Layered defense of administration screens | Gap | met: a permission always, sealed ones for the strongest, a recent sign-in for some, and a network address never enough alone once an administrator exists; not met: no continuous identity check, no device health check, no risk analysis | - |
