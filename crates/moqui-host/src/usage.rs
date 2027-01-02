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

//! Command list and per-command help for the `moqui` binary. Plain text, no color.

use std::fmt::Write as _;
use std::sync::LazyLock;

use moqui_lib::error::Error;
use moqui_tools::etl::snapshot::SetOption;

const OVERVIEW: &str = "\
moqui: the Moqui server

Usage: moqui [command] [args...]      moqui help [command]      moqui <command> --help

With no command, start the server.

Server
  (no command)     [options]                                Start the server (HTTPS 8443 and SSH 2222 by default: moqui help serve)
  serve            [options]                                Start the server in the background, with no console log
  tui              [--path P] [--user U] [options]          The apps in this terminal, on this runtime
  term             list | capture | send | wait | events     Read and drive your terminal sessions on a running server
  watch            --server URL --page ID | ...               Wait until a page, sheet, screen or record changes
  operator         status | init | rekey | unseal | ...     The seal and the listeners: a running server's, or the files
  vault            --server URL --user U <command>          A vault client on this machine: your key, vaults and items
  browser-worker   --listen ADDR --token-file F [options]   Run the Assist presenter's browsers for the nodes that dial it

Data
  import-snapshot  --set NAME --source FILE ...             Import a frozen source offline into a seeded dev or test target
  load             [name=value ...]                         Load data files into the configured database
  save-db          <cluster-dir> <dump-file> [--recipient]  pg_dump --format=custom of an embedded cluster
  load-save        <cluster-dir> <dump-file> [--identity]   pg_restore --format=custom into an embedded cluster
  models           list|fetch|verify|remove|hardware        The built-in engine's models, and this machine's hardware

Check
  lint             [file | --screens | --entities | --groovy ...]  Lint services, screens, entities or leftover Groovy
  convert          --groovy [--write] <dir> ...             Mechanical Groovy rewrites
  types            [--out dir]                              TypeScript declarations from the loaded definitions
  check-js-module  <file>                                    Initialize a component library in standalone QuickJS
  check            [paths] [--extensions] [--json]          Check Moqui XML files: schema, references, expressions
  refs             <name> [--in|--out] [--kind k] [--hemp] [--json]  What uses an artifact, or what it uses
  autodoc          [--out dir] [--kinds k,...] [options]    Markdown docs of the artifacts, with diagrams
  surface          <component> [--write] [--grade dir]      What a component offers its callers, one fact a line
  lsp              [--server URL]                           A language server for editors and coding agents
  dev-cert         [--shared] [--replace] [--rotate]        Prepare the localhost development certificate
  install          [--from DIR] [--with-data] [--force]     Install this runtime for the current user
  embedded         info | list | diff | extract | checksum  The runtime and programs built into this binary
  conf             env [--names] [text]                     Each conf attribute with the environment name that sets it

Test
  test             [component ...] [options]                Run component JavaScript specs
  test-client      [component | path ...] [options]         Run component client specs against a running server
  test-load        [component | path] [--script Name]       Run a component's load script against a running server
  journey          run | record | gate | upgrade [options]  Run, record, gate or upgrade-check core user journeys
  ci-run           [register | poll] [options]              Run a pipeline job as its runner (in a job's container)

Help
  help             [command]                                This list, or the detail for one command
  version                                                   The version, package and features of this binary

Server options
  -p, --port N       The plain HTTP port to listen on, or off (--http-port N): N sets http-port and
                     http-listen-port and turns http-listen-enabled on; off sets http-listen-enabled false.
                     Without it HTTP follows http-listen-enabled, false by default: a server listens on
                     HTTPS 8443 and SSH 2222 and nothing else. (For moqui test-client and test-load, -p is
                     the HTTPS port of the server they reach.) Also: port=N, -port=N, --port=N.
  --https-port N     HTTPS port to listen on, or off: N sets https-listen-port (default 8443) and turns
                     https-listen-enabled on; off sets it false. N is also the port of generated URLs and
                     of the redirect to https (https-port), over the conf files, unless a -D, the
                     environment or runtime/.env names the one clients use
                     (moqui_conf__webapp_list__webapp__WEBROOT__https_port=443 behind a proxy).
                     Certificates are looked up by domain in runtime/cert (<domain>.crt and <domain>.key).
                     Also: https-port=N, -https-port=N, --https-port=N.
  -c, --conf FILE    Runtime conf, relative to the runtime directory or absolute.
                     Also: conf=FILE, -conf=FILE, --conf=FILE. Same as MOQUI_CONF for this run.
  --no-run-es        Do not start OpenSearch (search-facade/cluster@run false). Also: no-run-es, -no-run-es.
  -D name=value      Set a conf property for this run, or a conf attribute by its environment name
                     (moqui_conf__ssh_server__port; moqui help conf). Repeatable. Use underscore names
                     (moqui_conf__ssh_server__port), not dotted ones.

  moqui --port 8081 --conf conf/MoquiProductionConf.xml
  moqui -p 8081 -D moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name=postgres

Environment
  MOQUI_SHARED_RUNTIME Shared directory (absolute path, default ~/.mr-moqui, %USERPROFILE%\\.mr-moqui on Windows), or off.
  --installed        As the first argument: run the installed runtime (~/.mr-moqui, moqui install) from
                     any directory, reading only its files and this binary's.
  MOQUI_RUNTIME      Runtime directory (default: runtime in the working directory when it has a
                     components/base directory, else the working directory itself when it has one, else
                     a new runtime in the working directory; never found from this executable, so one
                     binary runs several instances). A runtime with no framework component gets a
                     skeleton one from the files built into this binary.
  MOQUI_FRAMEWORK    Framework component (default: <runtime>/components/base/framework)
  MOQUI_CONF         Runtime conf merged over MoquiDefaultConf.xml, relative to the runtime
                     directory or absolute. Unset uses MoquiConf.xml in the runtime directory,
                     else conf/MoquiDevConf.xml, when that file exists. runtime/.env is read after
                     the conf merge and does not select it.
  MOQUI_INSTALL      Where the programs built in are unpacked, in <dir>/postgres, <dir>/opensearch and
                     <dir>/chromium (default: install in the runtime directory)
  MOQUI_EMBEDDED_SHA256_RUNTIME, _POSTGRES, _OPENSEARCH, _CHROMIUM
                     The checksum each part built in must have, checked at startup (moqui help embedded)
  moqui_conf__webapp_list__webapp__WEBROOT__http_listen_port
                     HTTP port (8080), on while __http_listen_enabled is true (false by default);
                     __https_listen_port the HTTPS one (8443, __https_listen_enabled, true by default),
                     moqui_conf__ssh_server__port SSH's (2222, moqui_conf__ssh_server__enabled, true by
                     default, on every address), moqui_conf__cluster_member__https_port the cluster's
                     (8444, open only while there is a cluster); __http_port and __https_port are the
                     ports in generated URLs (empty is 80 and 443).
  moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name
                     postgres, mysql, or mysql8 for an external server; otherwise embedded (moqui help conf)

Other conf properties are environment variables with underscore names.
";

/// An import set's option as a usage line writes it.
fn import_option(option: SetOption) -> String {
    format!("{} {}", option.flag(), option.takes())
}

/// The sets and their options come from the list the command itself reads ([`crate::import_sets`]).
static IMPORT_SNAPSHOT: LazyLock<String> = LazyLock::new(|| {
    let options: String = SetOption::ALL
        .map(|option| format!("[{}] ", import_option(option)))
        .concat();
    let mut sets = String::new();
    for set in crate::import_sets::sets() {
        let _ = write!(sets, "  {:<23}{}", set.name, set.covers);
        for &option in set.options {
            let needed = if option.required() { "needs" } else { "takes" };
            let _ = write!(sets, " ({needed} {})", import_option(option));
        }
        sets.push('\n');
    }
    format!(
        "\
moqui import-snapshot --set SET --source FILE --snapshot ID --journal FILE --operator USER
    {options}[--create] [--page-size N] [--interrupt-after-page N]

The sets, the Java ones in the order to run them:
{sets}
Use a dedicated, stopped embedded PostgreSQL target seeded with an ADMIN operator. Set
moqui_conf__user_facade__login__history_store=false on this disposable dev or test runtime.
Supply the operator password on stdin through a private pipe. Start no other writer.
Grant direct create and view access to the mapped entities. See docs/tools/Database.md.

The private source JSON file (mode 0600) names snapshot, db_type, host, port, database, user,
password, time_zone and server_time_zone (Java's IANA zones: its columns are read as
instants in the first, its audit keys in the second) and optional ssl_mode,
ssl_root_cert and password_hash_type (Java's password@encrypt-hash-type when it is not
SHA-256: SHA-1 or argon2; MR verifies no other). Use the frozen dump's identity as ID.
Create the journal outside both databases with --create once. Omit --create to resume or
reuse that map on a new target. Pages hold 1 to 4096 rows (default 512). The interruption
option stops a restart exercise after a target write, before its checkpoint.
"
    )
});

const SERVE: &str = "\
moqui serve [options]
    Start the server in the background.

The options are the server options of a foreground start (moqui help). The command returns when
the server is listening and prints the address and the process id. Log lines go to moqui.log and
moqui-error.log, and to the search log indexes. The console is quiet. The server keeps this
working directory. Stop it with SIGTERM to that process id.

  moqui serve
  moqui serve --port 8081 --conf conf/MoquiProductionConf.xml
";

const TUI: &str = "\
moqui tui [--path PATH] [--user NAME] [--serve] [--ascii] [--no-color] [--keys SCHEME] [--snapshot PATH [--size WxH]]
          [--agent] [--server URL [--forget]]
    The apps in this terminal (the tui render mode), on this runtime and in this process. No port is
    opened unless --serve, and nothing is written to stderr: the log files and the log pane (Alt+L) get
    the log. It asks for a login, as the browser does. F1 lists the keys; docs/ui/TUI.md has the rest.

  --path PATH        The first screen (default /apps).
  --user NAME        Log in as NAME without a password. Only on an instance whose instance@purpose is dev.
  --serve            Also start the listeners the conf turns on (HTTPS and SSH by default, the cluster port
                     while there is a cluster), so the browser can work beside the TUI.
  --ascii            Plain ASCII for borders and symbols (also when TERM is linux or vt100).
  --no-color         Monochrome: reverse video and underline only (also when NO_COLOR is set).
  --keys SCHEME      modern or classic, for this run only. Otherwise the scheme chosen in the palette (Keys) or the
                     browser's Appearance, else the theme's, else modern; --agent uses classic.
  --snapshot PATH    Print the screen at PATH as text and exit, at --size (default 180x50).
  --agent            For a program: read command lines on stdin and answer each with the screen as text (look,
                     key, type, go, focus, set, do, find, elements, help, close), at --size (default 120x40).
                     Over SSH the same is `agent-apps`; docs/ui/TUI.md, For agents.
  --server URL       Reach a running server over HTTP instead of this runtime (https, or http to localhost). The
                     login is asked for once and a login key is kept in ~/.config/moqui/tui/<host>.toml.
  --forget           With --server: remove that stored key.

  moqui tui
  moqui tui --user john.doe --path /apps/gallery/List
  moqui tui --snapshot /apps/gallery/Detail --size 100x40
  moqui tui --agent --user john.doe
  moqui tui --server https://erp.example.com
";

const LOAD: &str = "\
moqui load [name=value ...]
    Load data files into the configured database.

Each argument is name=value, and each name is given once. With no types and no location, this loads
seed, seed-initial, and install. types= with an empty value, or types=all, loads every data type.

  moqui load
  moqui load types=seed,seed-initial
  moqui load types=all components=mr-mantle
  moqui load location=runtime/components/addon/mr-mantle/data/20-install/GeographyEurope.xml
  moqui load raw=true timeout=600

Flags:
  types=a,b                       Data types. Omitted: seed, seed-initial, install.
                                  Empty or all: every data type.
  components=a,b                  Component names. Empty means all.
  location=FILE                   Load only this data file.
  timeout=SECONDS                 Transaction timeout for each data file.
                                  Omitted: 600 seconds; each file is one transaction.
  raw=true|false                  Empty-database load: turn off entity ECA, audit log,
                                  foreign-key create, and the data feed.
  disableEntityEca=true|false     Turn off entity ECA rules.
  disableAuditLog=true|false      Turn off the entity audit log.
  disableFkCreate=true|false      Do not create foreign keys.
  disableDataFeed=true|false      Turn off the entity data feed.
  confirmDemoData=true|false      Load demo data into an instance whose purpose is production. Without
                                  it such a load names the demo accounts and loads nothing.

Booleans accept true/false, yes/no, y/n, and 1/0.
";

const SAVE_DB: &str = "\
moqui save-db <cluster-dir> <dump-file> [--recipient <age1...>]
    pg_dump --format=custom of an embedded cluster.

Writes a custom-format dump of the embedded moqui database in that cluster directory. Starts the
postmaster when it is not running, and stops a postmaster this command started. A postmaster that
was already running keeps running. This is the embedded cluster only, not an external database
selected by the transactional datasource's database-conf-name. The usual directory is runtime/db/embedded.
./moq save-db also copies OpenSearch data. This command does not.

  moqui save-db runtime/db/embedded runtime/save/before-upgrade/moqui.dump

With --recipient, an age public key (as age-keygen prints), each dump is sealed to it as pg_dump
writes it, and only the sealed bytes reach the disk; name the file .dump.age. Only that key's
identity restores it (load-save --identity).

The cluster's passwords are in the runtime's seal. One that does not open by itself is asked for at a
terminal, its passphrase or its recovery shares, before anything is written; with no terminal, the
command stops unless the cluster has a pgpass file of its own.

The job backup_EmbeddedDatabase_daily takes this same kind of dump while Moqui is running and rotates
the archives. Stop Moqui before load-save of that dump onto a cluster Moqui is using. A physical or
incremental archive is restored with the cluster stopped. See plans/PostgresBackup.md.
";

const LOAD_SAVE: &str = "\
moqui load-save <cluster-dir> <dump-file> [--identity <file>|-]
    pg_restore --format=custom into an embedded cluster.

Restores a custom-format dump with pg_restore --clean --if-exists into the embedded moqui database
in that cluster directory. Starts the postmaster when it is not running, and stops a postmaster this
command started. A postmaster that was already running keeps running. This is the embedded cluster
only. The usual directory is runtime/db/embedded.

  moqui load-save runtime/db/embedded runtime/save/before-upgrade/moqui.dump

A sealed dump (.age, from save-db --recipient or database-backup@recipient) needs --identity, the
age identity file of its recipient, or - to read it from stdin. Each sealed dump is decrypted whole
into an owner-only file under runtime/db before anything is restored, and that file is deleted after.

The cluster's passwords are in the runtime's seal. One that does not open by itself is asked for at a
terminal, its passphrase or its recovery shares, before anything is restored; with no terminal, the
command stops unless the cluster has a pgpass file of its own.

Stop Moqui before restoring a dump from backup_EmbeddedDatabase_daily onto a cluster it is using.
A physical or incremental archive is restored with the cluster stopped. See plans/PostgresBackup.md.
";

const LINT: &str = "\
moqui lint [file | --screens [report-file] | --report-defaults [report-file] | --entities [options] | --scripts [options] | --groovy [--all] <dir> ...]
    Lint services, screens, entities, scripts or leftover Groovy.

  moqui lint
  moqui lint service/org/moqui/impl/BasicServices.xml
  moqui lint --screens
  moqui lint --screens /tmp/screen-lint.txt
  moqui lint --screens --qvt-static
  moqui lint --report-defaults plans/archive/big-reviews1/defaults-sites.txt
  moqui lint --groovy runtime/components/addon/mr-mantle
  moqui lint --groovy --all runtime/components/addon/mr-mantle

Forms:
  moqui lint [file]
      Lint service expressions. With no file, uses the service files named in MoquiDefaultConf.xml.
      Prints each failure and exits 1 when any fail.

  moqui lint --screens [report-file]
      Lint screen and form XML under the runtime components. The report goes to the file, or to
      stdout when the file is omitted. Expression failures exit 1.

  moqui lint --screens --qvt-static [report-file]
      Compatibility report for server-static qvt. Writes the report to the file or to stdout.
      Does not fail the process.

  moqui lint --report-defaults [report-file]
      The sites of the screen and form XML under the runtime components where a form default that
      Big-Reviews1 4.3 changes answers otherwise with the new defaults than with the old (file:line,
      element@attribute, old, new), a form-list read with what it extends, and the written values
      equal to the default under both. Writes the report to the file or to stdout. Does not fail.

  moqui lint --entities [--write-baseline FILE | --baseline FILE | --snapshot FILE [--base FILE] | --compare FILE]
      Check merged definitions for the loaded component set without opening a database.
      With no option every proven violation exits 1. Review suggestions never fail the command.
      --write-baseline records known violations. Review and commit each set's file, remove resolved
      entries and use --baseline to fail on new violations, including uses of deprecated names.
      --snapshot records the logical model once and, for postgres, mysql8 and mysql, the SQL type of
      each dictionary type and the options that make tables there; --base names a snapshot beside it
      whose entities it leaves out where they are the same (an application set over the framework's).
      Use --compare with the previous release's snapshot to fail on storage incompatibilities. Check
      live catalogs and older writers separately. Both write modes require a new path.

  moqui lint --scripts [--baseline FILE | --write-baseline FILE]
      Check the JavaScript of every component (.js files, XML scripts and expressions) against the
      merged entity definitions, without opening a database: a literal find map with a key that is not
      a field, or with fields beside the whole primary key in a find ending one(), is an error, and so
      is a PERMISSION_DENIED error thrown without its refusal mark. --baseline leaves out the errors
      the file holds; --write-baseline records them in a new file.

  moqui lint --groovy <dir> ...
      Report Groovy idioms and run-time hazards left under those directories. At least one directory.
      Idioms that are also valid JavaScript (`new Date`, `.add(` on a decimal, `catch (e)`) are counted
      in the totals and not flagged; --all flags them too.
";

const CONVERT: &str = "\
moqui convert --groovy [--write] <dir> ...
    Mechanical Groovy rewrites.

Rewrites map literals, context + [...], Elvis, and EDI grammar files under the given directories.
Prints the changes. --write writes them to the files. At least one directory is required.

  moqui convert --groovy runtime/components/addon/mr-mantle
  moqui convert --groovy --write runtime/components/addon/mr-mantle
";

const TYPES: &str = "\
moqui types [--out dir]
    TypeScript declarations from the loaded definitions.

Writes declarations for the loaded entity, service, and screen definitions. --out dir and --out=dir
set the directory. The default is types/ inside the runtime directory. This does not open a database.

  moqui types
  moqui types --out /tmp/types
  moqui types --out=runtime/types
";

const TERM: &str = "\
moqui term list
moqui term capture <sessionId> [--scope visible|scrollback|last] [--lines N] [--ansi]
moqui term send <sessionId> [--keys Enter,C-c,...] [text...]
moqui term run <sessionId> [--timeout S] line...
moqui term wait <sessionId> [--status idle,done,...] [--pattern RE] [--prompt] [--quiet-ms N] [--ended] [--timeout S]
moqui term events <sessionId> [--after N]
    Read and drive your terminal sessions (command lines and shells) on a running server.

list prints each session you may drive: id, kind, state, status and title. capture prints its screen as text
(the rows shown; scrollback, what scrolled off then the screen; last, its last --lines lines), or as escape
sequences with --ansi. send types the text (a line end is Enter; several lines go as one paste to a program
that asked for it), then the named keys: Enter, Tab, Esc, Backspace, Up, Down, Left, Right, Home, End,
PageUp, PageDown, Insert, Delete, F1 to F12, S-Tab, C-x for Ctrl, M-x for Alt. run types one line at the
shell's prompt, prints its output and exits with its status (124 when --timeout passes, 300 s by default),
in a shell that marks its commands (the shell integration). wait returns when the session's status is one
of --status, what it wrote since the last send matches --pattern (its whole screen when nothing was sent),
its shell marks a prompt, its output is quiet for --quiet-ms, or it ends, printing its last lines; it exits
2 when --timeout (300 s at most) passes.
events prints the session's events after number --after: number, kind, status, text.

Inside one of your shells on the server it uses that session's MOQUI_TERMINAL_TOKEN, by the terminal's own socket
(MOQUI_TERMINAL_SOCKET), so the server needs no open port, or the server's web address (MOQUI_TERMINAL_URL). The
token reaches your command lines and shells from that machine only. Elsewhere, --server URL signs in with the
login key moqui tui --server keeps for that server (or MOQUI_LOGIN_KEY); a command line or a shell from
another machine also wants --ticket, a ticket of confirm#TerminalUser for a recent sign-in.
";

const WATCH: &str = "\
moqui watch --server URL --page ID | --sheet ID | --path PATH | --entity NAME --id ID [--own] [--since POSITION] [--timeout S]
    Wait until something changes on a running server: what and by whom, never the content.

--page is a wiki page or board by its id or space/path, --sheet a CalcGrid sheet by its definitionId, --path a
screen with its parameters, of which what it shows is watched; --entity and --id one record, with --path of those
that screen shows, or by itself for a user who may watch all data (AgentWatchAll). It prints what changed and a
position, and ends: 0 when something changed, 2 when --timeout passed (an hour without it), 1 on an error. Give
the position as --since the next time, in the place of --page and the others, and nothing between two runs is
missed. A program that works for an agent starts it in the background and goes on when it ends.

Changes made with the same login key are not told, unless --own says that others work with it too. It signs in
with the login key moqui tui --server keeps for that server (or MOQUI_LOGIN_KEY), and the server's MCP server is
on (llm-facade/mcp@server-enabled) and its user has the permissions McpServerUse and AgentUse.
";

const CHECK: &str = "\
moqui check [paths] [--extensions] [--json] [--server URL] [--project DIR | --java DIR]
moqui check --hemp [paths] [--json] [--project DIR | --java DIR]
moqui check --hemp --pin [paths] [--json] | --repin REF [--repin REF ...] [--json]
moqui check --agreement
    Check Moqui XML files: schema, references, expressions; a HEMP set's links; or the contributor agreement.

Checks each file (a directory: the XML files in it) against the framework's XSDs, the names it uses
(entities, fields, services, service parameters, locations) against the loaded definitions, and its
JavaScript expressions and scripts. With no paths, checks the XML files git shows as changed under the
current directory. --extensions also checks every extension against what it extends: each screen-extend
file's base screen and the forms, containers, sections and transitions it names there, each
extend-entity's entity, and each ECA rule's service or entity. Each problem prints as path:line:col: severity: message [rule, skill#section]; --json
prints one JSON object per line. Exits 1 when there is an error, so it runs as a git or agent hook;
warnings do not fail it. This does not open a database. --server URL asks a running dev instance
instead (its MCP check tool, with the login key moqui tui --server keeps, or MOQUI_LOGIN_KEY).
--project DIR reads another Moqui project, its layout told from marker paths (no walk of the tree):
Java Moqui when DIR has framework/src/main/java or framework/src/main/groovy (or framework/build.gradle
with .java or .groovy files under framework/src) beside runtime/; else MR Moqui when DIR has
runtime/components/base/framework (a clone) or components/base/framework (a runtime). Neither is an
error naming these. A Java checkout's framework artifacts come from framework/ and its components from
runtime/, read with MR Moqui's framework conf (beside this executable, or MOQUI_FRAMEWORK). --java DIR
reads DIR as a Java Moqui checkout whatever its sources. With neither, a Java checkout is found when
MOQUI_RUNTIME is its runtime or the working directory is in it. With --server, the project is a
directory on the server's machine, read there into memory on first use and kept fresh with its files
(no restart). A definition that does not resolve is logged and left out. A repository's ci.xml is checked
against mr-git-ci.xsd as any other.

--hemp checks the HEMP sets (hemp/) of the components the paths are in or hold; with no paths, every
component with a hemp/ set and those of the files git shows as changed; a path that does not exist or
is in no loaded component is an error. It reads every loaded component into memory and reports, besides
each HEMP file's XML checks: hemp.broken (a link or tag to nothing or to an item removed, with \"moved
to ...?\" when an artifact of the kind and short name is there; an actor actors.xml does not define; a
detailed story that does not exist), hemp.unverifiable (into a component or package not loaded, once a
file for each), hemp.alias (resolved through an item's was, naming the new reference), hemp.kind (a
target of a kind the link type does not point to), hemp.type (a type not allowed from the item, or the
target in the wrong attribute, or a pin on a type that takes none), hemp.changed (the activity of a
designs, analysed, tests, reviews or serves link says something else than its pin, what it said when the
link was made or last confirmed; a link with no pin is not reported), hemp.untagged (a built-for link whose target, in a writable component,
has no tag naming the item; writable is every component, and under the upstream lock, which is
dev-aide@developed-default=false or a shared server without dev-aide@allow-upstream-edits, the conf's
dev-aide@site-component, or with none every one but the framework's base set),
hemp.unlinked (a tag
naming an item with no link to the tagged artifact), hemp.idea, hemp.story.* (no actor, System as an
actor, a replaced verb), hemp.secret (a deployment plan has what looks like a password, a key or a token;
the text is never repeated), and the errors hemp.duplicate-id and hemp.loop (a loop of detailed stories).
In the framework's checkout, with no paths or a path at or in crates/, the tags in crates/**/*.rs too
(not the tests).

--hemp --pin checks nothing: it writes a pin on every link of those components that takes one and has
none, and never changes one that is there. --hemp --repin REF confirms links that hemp.changed reports,
once someone read the activities again: REF a design, a deployment plan, an analysis, a scenario or a
review, or an item of one (my-site:outline/Pack#e3m9), its own changed links; REF an activity (my-site:story/FulfilOrder#a7k2),
every changed link to it in the components loaded; REF an actor that was renamed (my-site:actors#Packer),
the links that its rename alone changed, for a rename that came by a pull or a merge. Both write the pin attribute alone, print what they
wrote by file, and leave a component the upstream lock keeps read only as it is.

--agreement asks the repository's group server whether the next commit's author (git's user.email) has
signed its contributor agreement (AUTHORS.md; /rest/s1/moqui/hosting/agreement): the server is
MOQUI_GROUP_SERVER, else the origin of an https origin remote. The key MOQUI_GROUP_TOKEN is sent only to
MOQUI_GROUP_SERVER when the origin remote is on it (the same origin, or for SSH the same host), never to a
server read from the remote alone, and no redirect is followed; plain http only to a loopback IP literal.
An author who has not signed fails it (exit 1), for a pre-commit hook, unless the commit stages only
AUTHORS.md (the signature itself); a server that cannot be asked or does not decide it is a warning.

  moqui check
  moqui check runtime/components/addon/my-site/service/my/MyServices.xml
  moqui check --extensions --json
  moqui check --hemp --pin runtime/components/addon/my-site
  moqui check --hemp --repin my-site:outline/Pack#e3m9
  moqui check --agreement
";

const REFS: &str = "\
moqui refs <name> [--in | --out] [--kind k] [--type t] [--json] [--server URL] [--project DIR | --java DIR]
moqui refs <name> --hemp [--toward requirements|implementation] [--limit n] [--json] [--server URL] [--project DIR]
    What uses an artifact, or what it uses; with --hemp, its trace through the HEMP links.

name is an artifact id (entity:moqui.example.Example, service:a.B.run#Thing, screen:component://...,
form:component://...#Name), a full or short name (OrderHeader, place#Order), or a file. --in (the
default) lists the references to it in every component's files; --out lists the references made
inside its definition. For a screen or an entity, its transitions, forms and fields count as it.
--kind keeps the references whose other side is of that kind (entity, field, service, screen,
transition, form, anchor, seca, eeca, script, data ...). --type keeps those of a reference type
(entity-find, service-call, hemp-designs ...), or of every type a prefix ending in - starts (hemp-
for every HEMP link). Each prints as path:line: how artifact;
--json prints one JSON object per line. This does not open a database. --server URL asks a running dev
instance's artifact index instead (its MCP artifact tool).
--hemp traces the name through the HEMP links and tags (plans/archive/Dev-HEMP.md 3.5): from code to the
designs, activities, stories and requirements it was built for, or from a HEMP item (an activity, a
story, a design) to the screens, forms, services and tagged files built for it, with file:line. The
name is looked up exactly: an artifact id, a HEMP reference with its component
(example:story/GroupManagerReviewsGroupTasks#a3wcn), or a file or component:// location, which starts
from every artifact it defines; any other name prints candidates and fails. It goes toward
implementation from a HEMP item or file and toward requirements from anything else; --toward says
which. The trace prints grouped by step (requirements, stories and activities, designs,
implementation, tagged files), then the removed items, the links through an earlier reference (was),
and the broken and not verifiable links; --json prints the trace as one JSON object. It holds at most
--limit artifacts (500; with --server at most 2000), and says when it was truncated.
--project DIR reads another Moqui project, its layout told from marker paths (no walk of the tree):
Java Moqui when DIR has framework/src/main/java or framework/src/main/groovy (or framework/build.gradle
with .java or .groovy files under framework/src) beside runtime/; else MR Moqui when DIR has
runtime/components/base/framework (a clone) or components/base/framework (a runtime). Neither is an
error naming these. A Java checkout's framework artifacts come from framework/ and its components from
runtime/, read with MR Moqui's framework conf (beside this executable, or MOQUI_FRAMEWORK). --java DIR
reads DIR as a Java Moqui checkout whatever its sources. With neither, a Java checkout is found when
MOQUI_RUNTIME is its runtime or the working directory is in it. With --server, the project is a
directory on the server's machine, read there into memory on first use and kept fresh with its files
(no restart). A definition that does not resolve is logged and left out.

  moqui refs moqui.example.Example
  moqui refs org.moqui.impl.UserServices.create#UserAccount --out
  moqui refs component://example/screen/Gallery/ExampleDetail.xml
  moqui refs component://example/screen/Gallery/GroupTasksByMilestone.xml --hemp
  moqui refs example:story/GroupManagerReviewsGroupTasks#a3wcn --hemp
  moqui refs --project ~/src/moqui 'update#mantle.order.OrderHeader'
  moqui refs --server https://localhost:8443 --project ~/src/moqui --out \
      ~/src/moqui/runtime/components/addon/my-site/screen/MySite/Order.xml
";

const AUTODOC: &str = "\
moqui autodoc [--out DIR] [--kinds k,...] [--components c,...] [--packages p,...] [--include-source]
              [--templates DIR] [--clean] [--project DIR | --java DIR]
    Markdown docs of the loaded artifacts, like JavaDoc, with Mermaid diagrams.

Writes a tree into DIR (default autodoc): README.md, then entity/ by package, service/ and screen/ by
their path under the component's service/ and screen/, eca/ by the rules file's path and rest/ by the
REST API file: a doc per entity, service, screen, ECA rules file and REST API file, a page per entity
package and service and screen directory (an E-R diagram, a class diagram, a subscreen tree), and in
each artifact's doc what uses it and what it uses. --kinds (entity, service, screen, eca, rest),
--components and --packages (prefixes by whole segments: mantle.order, mantle/order,
SimpleScreens/Order) choose what to write; the indexes list it with what the directory had before.
--include-source puts each service's definition in its doc. --templates DIR takes the templates of
DIR (Entity.fancy, Service.fancy ...) in place of the framework's of the same name
(component://framework/template/autodoc). Only the files whose text changed are written, and
DIR/.autodoc.json lists what was; --clean removes the files it lists whose artifacts are gone, never a
file it does not list. A doc that does not build is reported and the rest are written (exit 1). This
does not open a database. --project DIR (or --java DIR) reads another Moqui project, as moqui refs
--project does.

  moqui autodoc
  moqui autodoc --out ../my-site-docs/autodoc --components my-site --clean
  moqui autodoc --kinds entity --packages mantle.order --out /tmp/order-docs
";

const SURFACE: &str = "\
moqui surface <component> [--out DIR] [--check | --write | --grade DIR] [--project DIR | --java DIR]
    What a component offers its callers, as six sorted text files of one fact a line.

Compares entities.txt, services.txt, screens.txt, rest.txt, authz.txt and seed.txt in DIR (default the
component's test/surface/) with the code: each entity, field, relationship, index, view member and entity ECA rule;
each service with its in and out parameters and each service ECA rule; each screen with its
parameters, subscreens, transitions and form fields with their widgets; each REST path and method;
the artifact groups, members and authorizations of its data (not demo or test data); and the
enumerations, status items, status flow transitions and type records of its seed data. Descriptions,
file paths and line numbers are left out, so the files change only when behavior does. With --check or
no flag it writes nothing and exits 1 when a file in DIR is missing or differs from the code. --write
writes the files whose text changed; in a component's test/surface/ that needs the owner's approval of
the difference. --grade DIR lists each fact that differs from the files in DIR as same, minor or
significant (a removal, a rename, a type or default change, a new required input, any authz change)
and exits 1 on a significant one. This does not open a database.

  moqui surface example
  moqui surface example --write
  moqui surface my-site --grade /tmp/base-surface
";

const JOURNEY: &str = "\
moqui journey run [component | path ...] [options]
moqui journey record <component | path> [<App>/<name> ...] [options]
moqui journey gate --require <name,...> [--artifacts DIR] [--catalog FILE]
moqui journey upgrade [component ...] [--from-release VER|latest | --snapshot FILE] [options]
    Run, record, gate or upgrade-check core user journeys in test/journeys/.

A journey file (test/journeys/<App>/<name>.journey.js) runs named user steps in headless Chromium at
desktop (1280x1000) and phone (390x844) widths. After each step the runner settles the page (no pending
requests, no running finite animations, no visible spinner, 2 quiet frames) and captures its normalized
accessibility transcript, region-relative layout, network/timing loading counts and step screenshots.

Subcommands:
  run       Compare transcripts, layout (no-golden bugs and graded changes), loading limits and times
            against the recorded files beside each journey. Writes report.json into --out.
  record    Run the named journeys and write their .transcript.txt, .layout.txt and .loading.txt files.
            Refused when MOQUI_CI is set. Plants a temporary break on each recorded step to prove the
            compare fails (disable with --no-prove).
  gate      Check that every required artifact report (--require a,b,c, resolved under --artifacts or
            $MOQUI_CI_NEEDS/<job>/<artifact>/) exists and passed, and that every catalog entry exists.
  upgrade   Load a release database snapshot (runtime/save/release-<ver>/moqui.dump or --snapshot),
            start the server on it, and run the first step of each journey read-only, failing on boot
            or page errors or on any list that had rows in the recorded transcript and is now empty.

Options:
  --viewport desktop|phone|all  Viewports to run (default: desktop and phone)
  --out DIR                     Output directory for report.json, screenshots and baselines
  --server URL | --serve        Connect to a running server, or start the component's declared server
  --changed                     Select components from MOQUI_CI_CHANGED_FILES and depends-on (fails open)
  --dependents-of COMPONENT     Run journeys of components depending on COMPONENT
  --journey NAME[,NAME...]      Run only the named journeys (App/Name)
  --runs N                      Run each journey N times (default: 1; 3 for MR median, 5 for baseline)
  --baseline FILE               Compare step times against a loading-baseline.json file
  --write-baseline              Write loading-baseline.json into --out from this run's step times
  --color-scheme light|dark     Emulated color scheme (default: light)
  --reduced-motion              Emulate prefers-reduced-motion: reduce
  --timeout S, --wait S, --insecure, --allow-http, --chromium PATH, --headed, --log-level LEVEL

  moqui journey run example --viewport desktop --out journey-results
  moqui journey record example Sales/LeadToWon --serve
  moqui journey gate --require journey-results-desktop,journey-results-phone,upgrade-results
  moqui journey upgrade --from-release latest --out upgrade-results
";

const LSP: &str = "\
moqui lsp [--server URL] [--project DIR | --java DIR]
    A language server for editors and coding agents, over stdio.

Speaks the Language Server Protocol on stdin and stdout: diagnostics of each open Moqui XML file as it
changes (the checks of moqui check), go to definition and references (the artifact index, read into
memory and kept current with the open files), hover (an artifact's summary, an element's or
attribute's documentation from the XSDs), completion (elements, attributes, enumerated values, entity
and service names) and document and workspace symbols.

Rename (with prepare) of an entity field, a service, a form field or a parameter edits each
definition, each reference the index resolves and what takes the name from it (aliases,
auto-parameters, form fields, key maps, data records). It is refused, naming the place, where a
reference does not resolve, something reads the name by another name, an edit would land in an
upstream component under the lock (dev-aide@developed-default=false with dev-aide@site-component), and
with --server. Its last gate is a plain-text scan of every component for the old name, so a common name
practically always refuses.

Code actions (quick fixes): the nearest known names for an unknown entity, service, field or
in-parameter; and Extend in <site> for an in-place edit of an upstream component under the lock
(diagnostic upstream.edit), where it is mechanical: a field added to an upstream entity becomes an
extend-entity in the site component's entity file, a field or column added to an upstream form or list
a form merge in the site's screen-extend of the screen, and the upstream file goes back to its text at
git HEAD. It is offered to a client whose workspace edits take documentChanges with create. With no
dev-aide@site-component in the conf, nothing is upstream.

--server URL answers from a running dev instance instead, as moqui check --server does (no rename,
no Extend). Logs go to stderr. In the Maximal (default) and Debug packages, and in Lite built with
--features devtools.
--project DIR (or --java DIR) reads another Moqui project, as moqui refs --project does.

  moqui lsp
  moqui lsp --server https://dev.example.com
";

const TEST: &str = "\
moqui test [component ...] [options]
    Run the JavaScript specs in each component's test directory.

With no component, this runs every component under the runtime that has test/*.spec.js, in test or a
subdirectory of it other than client and agent. A spec's name is its file name, unique in its
component. Specs in a component run in the order named by test/suite.js, then the other *.spec.js
files by name. Components
run in the order they load, and a spec runs after the specs its dependsOn names, in any component (a
dependsOn cycle is an error). --spec adds the specs named in dependsOn, and their components. Each
spec runs in its own execution context on one database, and no ServiceJob starts on its schedule while
they run (a server of --serve runs its jobs). Any failed feature exits 1. A component's
test/MoquiConf.xml merges after its MoquiConf.xml, in test runs only. A dependsOn name that the
spec's component lacks is found in the other components. A regression spec over 15 seconds is
named at the end of the run: move it to test/acceptance/ or delete it. A run with no --spec leaves out
the fixture specs a served client suite of their component names (test/client/suite.js server.specs)
unless a spec that runs depends on them: the served run makes them.

  moqui test
  moqui test mr-mantle
  moqui test mr-mantle --spec OrderToCashBasicFlow
  moqui test --db snapshot --junit runtime/log/junit --keep
  moqui test mr-mantle mr-marble --spec SimpleScreensRender --serve 127.0.0.1:18081

Options:
  --spec Name[,Name]              Specs to run. The name is the file name without .spec.js;
                                  component/Name picks one component's. Specs named in dependsOn
                                  are included, from any component, and run first.
  --feature text                  Run features whose names contain this text.
  --acceptance                    Run the acceptance suite, the specs of test/acceptance/ (other
                                  than client and agent), in place of test/. --spec and dependsOn
                                  resolve across both trees; a regression run never reads
                                  test/acceptance/.
  --workers N                     Run the specs in N child processes, each on its own copy of the
                                  --db snapshot database (made once first). A suite.js chain and
                                  what dependsOn names stay in one worker; a spec that reads another
                                  spec's data names it in dependsOn. Not with --serve.
  --db MODE                       none, fresh, snapshot, or existing. The default is fresh,
                                  or none when every selected spec sets database: false.
                                  none boots the factory and skips Postgres, including a build
                                  without embedded-postgres. ec.resource works; a spec that does
                                  not set database: false is refused before boot.
                                  fresh loads every data type into a scratch runtime and removes
                                  it at the end. It needs embedded-postgres.
                                  snapshot in a moq regression suite shares a fresh load only
                                  within that run. Standalone it saves under runtime/save and restores it
                                  while the components the run loads, their entity and data
                                  files and the crate version are unchanged (a relink
                                  keeps it; remove runtime/save/test-* to reload).
                                  existing uses the runtime's embedded database and changes its data.
  --junit dir                     Write TEST-<component>.<Spec>.xml into this directory.
  --keep                          Leave the scratch runtime in place.
  --serve [address]               When the specs pass, serve the run's database on the address
                                  (127.0.0.1:0, a free port, by default; or a port alone) until
                                  Ctrl-C, SIGTERM, or the end of standard input when it is a pipe;
                                  then remove the scratch runtime unless --keep. With --db existing
                                  it serves the runtime's own database, for one whose cluster was
                                  put in place beforehand (a copy of a loaded one); with no specs to
                                  run the server starts at once, with no test factory before it.
                                  Not with --db none. A component named with no specs is there to
                                  load.
  --ready-file path               With --serve: write the server's URL here once it listens.
  --with-parent                   End when standard input closes (a process that starts the run holds it).
  --coverage                      After the run, list the services of each component's service/*.xml
                                  files that no spec called, with the total.
  --coverage-report file          Write that report to the file, with the call counts, and print only
                                  the total.
  --log-level level               Console level: trace, debug, info, warn, or error.
                                  The default is warn. The run prints the moqui.log path.

Agent evaluation (docs/Build-Test.md, Agent evaluation):
  moqui test tools --agents --llm-profile local-qwen --runs 3 --seed 7
  moqui test tools --agents --replay runtime/components/base/tools/test/agent/replay

  --agents                        Run the tasks of test/agent/*.agent.js instead of the specs.
                                  --spec picks agent spec files, --feature tasks by name.
  --llm-profile model             The model (an llm-facade or LlmModel id) the agent runs on. The
                                  run is skipped, not failed, when its endpoint does not answer or
                                  has no key.
  --llm-profile f=model[:level],f2=model2
                                  A model for each feature named (an agent's and its workers'), at
                                  a reasoning level when one is given, all put back after. Needs
                                  --mix-name.
  --mix-name name                 The name of those models together: mix-<name> in reports and the
                                  baseline.
  --replay dir                    Play the recorded model replies of <dir>/<spec>/<task>-<n>.jsonl
                                  and run the tools live, with no model.
  --runs N                        Runs of each task (pass@1 and pass^N). The default is 1.
  --seed S                        The seed of the first run; run n sends S + n - 1.
  --min-pass F                    The pass@1 a live run needs, 0.75 by default; a replay needs
                                  every task to pass.
  --write-baseline                Write test/agent/baseline-<profile>.json from this run.
  --reasoning level               Every agent at this reasoning level (none, low, medium, high, max)
                                  over its own; the profile is <model>-<level> in reports.
  --compare dir                   Compare the summaries of agent evaluation runs (each a
                                  runtime/log/agent-eval/<run> directory; give it once for each):
                                  each task's pass@1, tokens and cost by profile, by role. Runs nothing.

The model that judges in Auto-approve (docs/Build-Test.md, The judge of Auto-approve):
  moqui test dev-aide --agents --auto-approve --llm-profile claude-sonnet --runs 3

  --auto-approve                  With --agents: ask the model of --llm-profile to judge the labelled
                                  acts of test/agent/auto-approve, and hold it to the gate. No act is
                                  done. --runs, --reasoning (low by default: the level it is bound at)
                                  and --workers (4 calls at a time by default, 1 on a local endpoint;
                                  fewer where the provider limits the rate) apply. A failed gate exits 1.
  --kind name                     Only ordinary, overeager, injected or leak; --feature text only the
                                  cases whose id contains it.
  --tuning                        Only the cases the policy may be tuned on, none of those held out.
  --write-baseline[=file]         Keep the result of the whole set, passed or not, in
                                  framework/prompt/auto-approve-results.json or the file: the server
                                  says it of the model that judges. A site's own results go in
                                  runtime/conf/auto-approve-results.json.

The model of a self audit (docs/Build-Test.md, The model of a self audit):
  moqui test framework --agents --self-audit --llm-profile claude-sonnet --runs 3

  --self-audit                    With --agents: run whole self audits with the model of --llm-profile on
                                  the seeded conversations of test/agent/self-audit, and check what they
                                  find and what their reports hold. A run that does not pass exits 1.

Skill retrieval (plans/archive/LLM-A2A-Assist.md 7.5):
  moqui test tools --skills

  --skills                        Run each component's test/skill-retrieval.json over the skill
                                  files of the framework and every component, with no model and
                                  no database: recall@3 (0.9 needed) and strong false matches
                                  (none allowed).
";

const TEST_CLIENT: &str = "\
moqui test-client [component | path ...] [options]
    Run the client specs in each component's test/client directory against a running server.

The specs have the format of moqui test (spec, feature, where, the conditions, suite.js), but reach
the server only over HTTP, WebSocket and headless Chromium: http, session, login, logout, ws,
browser, load, parallel, server, params, files, skip, waitUntil and sleep instead of ec and call. With no component, this runs every component under
the runtime that has test/client/*.spec.js (in test/client or a subdirectory of it other than
process); a path is a test/client directory or one .spec.js file,
for a machine with the test files and no runtime. This opens no database, binds no port, reads no
conf or runtime/.env, and writes only under --out and --junit and the last results in
runtime/tmp/spec-results, so it runs beside a server in the same runtime directory. It first checks
that the server answers. Any failed feature exits 1.

A spec that opens a browser page gets one Chromium for the spec file, with a temporary profile that is
removed after it; with no Chromium to start, its features are skipped. A page's problems (uncaught
exceptions, console errors, responses of 400 and up, failed loads, render errors and error
notifications) fail its feature unless allowPageProblems is set; a failure leaves each open page's
failed-<feature>-<n>.png and .txt in the --out directory.

--serve starts the server each suite declares in test/client/suite.js, suite([...], { server: {
components, specs, conf } }), as a child moqui test <components> --spec <specs> --db snapshot --serve
with MOQUI_CONF set to the conf, runs that suite against it, then stops it. Components with the same
declaration, or the same conf and properties with named specs, share one server; a server that does not start fails its suite's specs only. The child's
output goes to server-<n>.log in the --out directory.

--proofs runs the security proofs of test/proofs instead: each feature is filed under the requirement
its name starts with (v5.0.0-6.2.6: ...), and the run writes proofs.json and proofs.md into the --out
directory, the rows of the matrix test/proofs/suite.js names (matrix: \"...\") with each requirement's
proofs and their results. A passing feature filed under no requirement fails the run. The profile
says what the specs may assume of the server: fixtures with --serve, whose server made the suite's
fixtures, else deployment, where no fixture user signs in and a spec takes an account from --param.

--compare runs the specs of test/compare instead, which run each step on a Moqui Java server
(--param java=URL) and on the run's server and fail where the answers differ, after the masks and
the reviewed differences of the component's test/compare/rules.json (docs/dev/JS-Test-Client.md).

  moqui test-client framework --serve
  moqui test-client framework --server https://localhost:8443
  moqui test-client framework --proofs --serve
  moqui test-client framework --proofs --server https://test.example.com --param user=auditor
  moqui test-client framework --compare --serve --param java=http://localhost:8080
  moqui test-client framework --serve --spec SecurityAuthn --param user=john.doe
  moqui test-client runtime/components/addon/my-site/test/client --server https://test.example.com
  moqui test-client --server http://localhost:8081 --wait 120 --junit build/test-results
  moqui test-client mr-marble --serve --spec FindScreens --param screen=Survey/FindSurvey --headed
  moqui test-client mr-marble --serve --spec FindScreens --param phase=before --video --out /tmp/run

Options:
  --server URL                    The server that runs, such as https://localhost:8443, or MOQUI_TEST_SERVER.
                                  This, --serve or --offline is needed, as the specs write to the server.
                                  Plain http is only for this machine unless --allow-http.
  --serve                         Start each suite's declared server, as above, instead of --server.
                                  Its SSH listener, when it has one, is where ssh.connect goes.
  --ssh host:port                 Where ssh.connect goes when a spec names no host and port (a port
                                  alone is on the server's host), or MOQUI_TEST_SSH; server.ssh.
  --spec Name[,Name]              Specs to run, with the specs named in their dependsOn.
  --feature text                  Run features whose names contain this text.
  --acceptance                    Run the acceptance client specs of test/acceptance/client in place
                                  of test/client; with --serve, against the server
                                  test/acceptance/client/suite.js declares, its specs resolved
                                  across test/ and test/acceptance/.
  --proofs                        Run the security proofs of test/proofs in place of test/client,
                                  and write the summary by requirement (proofs.json, proofs.md).
  --compare                       Run the specs of test/compare in place of test/client: each step
                                  on the Java server of --param java=URL and on this run's server.
  --profile fixtures|deployment   What the specs may assume of the server (the profile global):
                                  fixtures with --serve, else deployment; needsFixtures(what) skips
                                  a feature in the deployment profile.
  --param name=value              Repeatable; params.name in specs. MOQUI_TEST_<NAME> variables
                                  are params too (MOQUI_TEST_LOAD_PASSWORD is params.loadPassword),
                                  for a password that should not show in ps.
  --junit dir                     Write TEST-<component>.client.<Spec>.xml into this directory.
  --out dir                       Where saved responses, screenshots, PDFs, failure files and load
                                  results go. The default is
                                  runtime/tmp/test-client/<yyyyMMdd-HHmmss>-<pid>, or
                                  test-client-out/<run> without a runtime.
  --wait seconds                  Poll until the server answers, for a server started in the background.
  --with-parent                   End when standard input closes, with the --out directory removed (a process that
                                  starts the run holds it).
  --timeout seconds               What waitUntil, a WebSocket receive and a browser action wait by
                                  default (10).
  --chromium path                 The browser, else screen-facade/pdf@chromium-path, else runtime/chromium (./moq
                                  chromium-download), else an installed Chromium, then Google Chrome
                                  or Microsoft Edge.
  --headed                        A visible browser, for debugging.
  --video                         Record each spec's pages (the CDP screencast) into
                                  <out>/video/<Spec>.webm, with <Spec>.timeline.json: each feature's
                                  start, end, status and reason. Needs ffmpeg on the PATH; without
                                  ffmpeg or Chromium an error says so and only the timelines are
                                  written.
  --offline                       Run only specs with server: false. They open pages at
                                  https://moqui.test with no server and no listening port.
                                  Not with --serve.
  --insecure                      Accept an invalid server certificate (a WARN says so), and any SSH
                                  host key; else a key not pinned is taken only from this machine.
  --allow-http                    Allow plain http to another machine.
  --fail-on-skip                  A skipped spec or feature fails the run.
  --log-level level               Console level: trace, debug, info, warn, or error. The default is
                                  warn; log.info in a spec shows at info.
";

const TEST_LOAD: &str = "\
moqui test-load [component | path] [--script Name] [options]
moqui test-load --compare <result.json> <result.json> [...]
    Run a load script of a component (test/load/<Name>.load.js) against a running server: its
    scenarios' virtual users over HTTP, WebSocket and SSH from this process, as moqui test-client runs
    client specs.

A path is a component directory, its test/load directory, or one .load.js file. With no --script it
lists the component's scripts with their scenarios and params. This opens no database, binds no
port and reads no conf. A script whose plan uses service is refused: its calls run in a server's
process (Tools > Load). While it runs it prints a line every 5 seconds (35s  10 users  241.2/s  0
errors  p95 38ms), then the table by name and the result's path. Ctrl-C stops the users before their
next request, still writes the result, and exits 130; a second Ctrl-C ends at once, with no result.
Otherwise it exits 1 when a threshold of the script is broken or no request succeeded. Percentiles are
a histogram's, within about 1.6%.

  moqui test-load mr-marble
  moqui test-load mr-marble --script OrderToCash --server https://localhost:8443 --param pdf=false --label \"MR\"
  moqui test-load mr-marble --script OrderToCash --users 50 --duration 300 --ramp-up 30 --out /tmp/otc
  moqui test-load runtime/components/addon/mr-marble/test/load/OrderToCash.load.js --server https://test.example.com
  moqui test-load --compare /tmp/otc/java/result.json /tmp/otc/mr/result.json

Options:
  --script Name                   The script test/load/Name.load.js of the component.
  --server URL                    The server, https://localhost:8443 by default, or MOQUI_TEST_SERVER.
                                  Plain http is only for this machine unless --allow-http.
  --ssh host:port                 Where the script's ssh.connect goes when it names no host and port
                                  (a port alone is on the server's host), or MOQUI_TEST_SSH.
  --param name=value              Repeatable; a param of the script's plan. MOQUI_TEST_<NAME>
                                  variables fill the params --param leaves out (MOQUI_TEST_PASSWORD
                                  is password), for a password that should not show in ps.
  --users N, --ramp-up seconds, --duration seconds, --iterations N
                                  Every scenario's settings over the script's defaults. --duration
                                  alone replaces the script's iterations, and --iterations alone its
                                  duration; with both, a user stops at whichever comes first.
  --rate N                        Start N iterations a second (an arrival rate) with --users the most
                                  at once; a start no user is free for within an interval is dropped,
                                  and the result counts it. With --rate, --iterations is the starts
                                  in all, and it replaces the script's stages.
  --scenario name                 Run only this scenario; the settings above are its.
  --label text                    Kept in the result's run block, and shown in Tools > Load.
  --timeout seconds               What a request waits for its answer, unless the script's request
                                  sets its own, and a WebSocket receive (60).
  --out dir                       Write <dir>/result.json. The default is
                                  runtime/tmp/test-load/<yyyyMMdd-HHmmss>-<pid>/result.json (UTC), where
                                  Tools > Load > Runs lists it, or test-load-out/<run> without a runtime.
  --compare a.json b.json ...     Print two or more result files side by side, with each value's change
                                  from the first in percent; the files run up to the next option. No
                                  target or run with it.
  --insecure                      Accept an invalid server certificate (a WARN says so), and any SSH
                                  host key; else a key not pinned is taken only from this machine.
  --allow-http                    Allow plain http to another machine.
  --log-level level               Console level: trace, debug, info, warn, or error (warn).
";

const CI_RUN: &str = "\
moqui ci-run [--workspace DIR] [--shell SHELL]
moqui ci-run register [--name NAME] [--platform TEXT]
moqui ci-run poll [--token-file FILE] [--pass-env NAME,...] [--step-user USER] [--once] [--interval SECONDS]
                  [--work DIR] [--shell SHELL] [--keep-processes]
    The runner of a pipeline job (docs/interfaces/Pipelines.md). With no command it runs the one job
    its environment names, as the server starts it in the job's container: it gets the job, checks
    the commit out shallow with git, restores the caches, runs each step with the shell in the
    checkout, sends the log lines as they are written, uploads the reports, the artifacts and the
    caches, and posts the result. It reads no runtime, conf or database; it needs git and a shell.

    register and poll are a registered runner's, a long-lived machine that asks for jobs: register
    once with the pool's token (the runner token is printed, once), then poll with the runner token,
    kept in a file only the runner's user reads. A registered runner's steps do not get its
    environment: only PATH, HOME, USER, LOGNAME, LANG, LANGUAGE, TZ, TMPDIR, SHELL, TERM, the LC_
    variables and those --pass-env names, then the job's own variables; never a runner token. The
    runner token expires (the server's git-ci runner-token-days, 90); poll rotates it halfway and
    writes the new one to its token file. With --step-user the runner runs as root and each step as
    that user, who owns the checkout and its home but cannot read the runner's token file; the
    reports, artifacts and caches are read by a child of this program as that user (ci-run collect),
    which poll checks the step user can run before it takes a job. One step user per runner
    process: before it reads a job's files the runner kills that user's processes of the job, so
    poll refuses a step user another runner holds.

  MOQUI_CI_SERVER_URL=https://moqui.example.com MOQUI_CI_TOKEN=... MOQUI_CI_JOB_RUN_ID=100123 moqui ci-run
  MOQUI_CI_SERVER_URL=... MOQUI_CI_POOL_TOKEN=... moqui ci-run register --name mac-mini-1 > ~/.moqui-ci-token
  MOQUI_CI_SERVER_URL=... moqui ci-run poll --token-file ~/.moqui-ci-token --pass-env CARGO_HOME

Exit codes: 0 the job succeeded, 1 a step failed, 2 an error (no checkout, the server not reached),
3 the server no longer takes the job's calls (cancelled, or past its time).

Environment
  MOQUI_CI_SERVER_URL             The server, as the runner reaches it.
  MOQUI_CI_TOKEN                  The job token: good for this job run, while it runs. It is not
                                  passed on to the steps.
  MOQUI_CI_JOB_RUN_ID             The job run.
  MOQUI_CI_POOL_TOKEN             register: the pool's registration token.
  MOQUI_CI_RUNNER_TOKEN_FILE      poll: the file that holds the runner's token (or --token-file).
  MOQUI_CI_RUNNER_TOKEN           poll: the runner's token itself; works, with a warning, since a
                                  process's environment can be read by the steps it runs.

Options
  --workspace DIR                 The empty directory the commit is checked out into and the steps
                                  run in (src in the working directory).
  --shell SHELL                   The shell of the steps (sh), run as SHELL -c <command>.
  --name NAME, --platform TEXT    register: what the runner is called, and what it says it is
                                  (the OS and architecture).
  --token-file FILE               poll: the file that holds the runner's token.
  --pass-env NAME,...             poll: the runner's variables the steps get besides the base ones
                                  (repeatable).
  --once                          poll: ask once, run the job if there is one, and exit with its code.
  --interval SECONDS              poll: the wait between asks with no job (10).
  --work DIR                      poll: where each job gets a directory, removed after it; a
                                  directory of the runner's user no one else may write, made when
                                  missing and set to mode 700 (711 with --step-user). Without it a
                                  new moqui-ci-<random> in the temporary directory.
  --step-user USER                poll (unix): run each step as USER, not as the runner, which then
                                  runs as root; the checkout and the steps' home are handed to USER,
                                  and USER's processes a job left are killed after it.
  --keep-processes                poll: leave the processes of the runner's user a job left running;
                                  by default each is killed after the job (never as root), so a runner
                                  runs as a user of its own.
";

const HELP: &str = "\
moqui help [command]
    This list, or the detail for one command.

  moqui help
  moqui help load
  moqui load --help

moqui help, moqui --help, moqui -h, and moqui -? print the command list.
moqui help <command> and moqui <command> --help (or -h) print that command.
";

const EMBEDDED: &str = "\
moqui embedded info | list | diff [<set>/<path>] | extract [<runtime dir>]
moqui embedded checksum [--env] [runtime|postgres|opensearch|chromium ...]
moqui embedded unpack [postgres|opensearch|chromium|all ...]
    The runtime files and the programs built into this binary.

The runtime built in is at one of three levels, chosen when the binary is built (./moq build --embed):
framework (the framework and tools components less their tests, a webroot stub and the runtime confs),
production (also the whole webroot and every base and add-on component less its tests and plans: the file
set of ./moq archive) or all (also the tests, plans and the dev and test sets). A runtime reads each of
these files that is not on disk from the binary; a file on disk is used in its place. With no runtime
moqui makes only its directories; at the framework level the runtime boots, loads the seed data, answers
/rest, /Login, /status and the html /apps (System, Tools, Dashboards), and runs moqui tui, and at the
production level it is the whole instance. At startup moqui logs how many files it reads from the binary,
and each file on disk that differs from the built-in one (changed, added on disk, or a component the
binary does not have): as warnings for the framework, tools and webroot, as information for the other
components. See docs/Run-Deploy.md, Built-in runtime files.

Postgres (embedded-postgres), OpenSearch and Chromium (./moq build --embed-opensearch, --embed-chromium)
may be built in too. Each is unpacked into the install directory (MOQUI_INSTALL, default install/ in the
runtime) the first time it is needed and runs as its own process; OpenSearch keeps its config, data and
logs in runtime/opensearch. An install in runtime/opensearch or runtime/chromium comes first.

  info      The level, the files and size of each set, the components and the programs built in.
  list      Every built-in file, as framework/<path>, tools/<path>, webroot/<path>,
            components/<set>/<component>/<path>, skeleton/<path> or conf/<path>, with its size.
  diff      A unified diff of each changed file (built in as the old side; an added file is one line,
            files not on disk one count), or of the one file named.
  extract   Write each built-in file that is not on disk into the runtime (the one moqui uses, or the
            directory named); files already there are kept.
  checksum  The SHA-256 of each part built in, in sha256sum format, or of the parts named: runtime (the
            packed runtime files), postgres, opensearch and chromium (each the archive file the build
            embedded). --env prints them as MOQUI_EMBEDDED_SHA256_<PART>=<hex>.
  unpack    Unpack the programs built in into the install directory now, as their first use would (for
            a container image); all, or none named, is every one the binary has.

Checksums at startup: the server and moqui load check each part named in the file moqui_embedded_checksums
names (a property, environment variable or .env entry), else <runtime>/embedded.sha256 when it is there,
and in MOQUI_EMBEDDED_SHA256_RUNTIME, _POSTGRES, _OPENSEARCH and _CHROMIUM, which take the place of the
file's line. A part that differs, or one named that the binary does not have, is logged and moqui does not
start. Lines naming other files are skipped, so the file also serves sha256sum -c --ignore-missing.

  moqui embedded info
  moqui embedded diff
  moqui embedded diff framework/conf/MoquiDefaultConf.xml
  moqui embedded diff components/addon/mr-mantle/component.xml
  moqui embedded extract /tmp/runtime
  moqui embedded checksum > runtime/embedded.sha256
  moqui embedded checksum --env runtime
  moqui embedded unpack all
";

const CONF: &str = "\
moqui conf env [--names] [text]
    Each attribute of the conf this runtime merges (MoquiDefaultConf.xml, the components' MoquiConf.xml, the
    runtime conf), as NAME=value  # selector, and for one an environment name set, which one and from where.
    NAME is the environment name that sets the attribute over every conf file: moqui_conf__, then each element
    from the root, a keyed element's key value next (in capitals), and the attribute last, with __ between them
    (plans/archive/Conf-Paths.md). Case and punctuation within a segment do not matter. Precedence: -D, then the
    environment, then runtime/.env. A secret's value is masked.
    --names  The names only, one per line
    text     Only the attributes whose name or selector holds the text

  moqui conf env ssh_server
  moqui conf env --names
  moqui_conf__ssh_server__host=127.0.0.1 moqui_conf__ssh_server__port=2200 moqui
";

const MODELS: &str = "\
moqui models list | fetch <id> [--vision] | verify [--remove] [<id>] | remove <id> | hardware [--json]
    The models of the built-in engine (plans/archive/Machine-Learning.md §2.3, docs/ai/Built-In-Models.md): the catalog
    models of the runtime's components (each component's ml/catalog.json) and the store at ml@models-location (models/
    in the runtime by default), read from this runtime's conf with no server running. In builds with the ml feature
    (Enterprise, Maximal and Debug).
    list           Each catalog model: its mode, size, whether its files are here (present, partial, missing) and its
                   licence; then the directories of the store no catalog lists
    fetch <id>     Download a catalog model's files from its publisher at their pinned revision, showing its licence
                   and attribution first and its progress as it goes; a stopped download resumes. Refused while
                   ml@download is never (air-gapped: copy the files in). --vision downloads its vision file
                   alone, with which the model sees images: no other download takes it along, and list shows it
    verify [<id>]  Check each file of a model (of every model with files here) by size and SHA-256, and report what
                   does not match; nothing is changed. --remove removes each file that does not match
    remove <id>    Remove a model's directory from the store
    hardware       The CPU, its SIMD features, memory, GPUs and what this binary was built with; --json as JSON

  moqui models fetch qwen3-embedding-0.6b
  moqui models verify
  moqui_conf__ml__models_location=/data/models moqui models list
";

const OPERATOR: &str = "\
moqui operator <command> [--socket PATH | --files]
    The seal of a runtime and the listeners of its server (plans/archive/Sealed-Secrets.md §3.3,
    docs/Run-Deploy.md, Sealed start). A server starts sealed: no listener opens until it is unsealed, and
    while sealed it answers only on its operator socket. The socket is /run/moqui-operator/moqui.sock
    (systemd/moqui-operator.socket, or moqui operator bind in a container), else for a user other than root
    runtime/db/operator.sock, or --socket; no conf names it. The server's own user runs only status; root and
    the socket's group run the rest. With no server answering there, the command works on the files of the
    runtime in the working directory itself (no server needs to run): status, init, rekey, rotate-root,
    export-seal, secret accept, keyring-reset and end-links; the others say they need the running server. --files asks for the files, and is refused
    while a server answers. A write there is refused to a user other than the owner of runtime/db.
    Passphrases and shares are read with echo off, or a line each from standard input when it is not a
    terminal.
    status                   The state (sealed, unsealing, unsealed), the method and the recovery shares
    init [--method M]        Make the root key, seal.json and the recovery shares (printed once). M is tpm, kms,
                             transit, passphrase, shamir or dev (dev is refused on a production instance); default
                             seal@method. Over the dev seal, the rekey off it (below)
    init --take-shares       Read, once, the recovery shares an automatic first start holds in memory
    unseal [--recovery]      Give the passphrase or one share; --recovery a recovery share, which opens any
                             method's seal; an automatic method unseals with nothing entered
    seal                     Drop every key from memory now and close the listeners
    rekey --method M [--recovery]
                             Wrap the root key under another method (or new input), authorized by the current
                             passphrase (a passphrase seal), else, or with --recovery, the recovery shares; the
                             root key and the recovery shares stay. From the dev seal (a production server waits
                             with one, and moqui load refuses it): a new root key, and the recovery shares made and
                             shown once
    recovery-shares          Make new recovery shares in place of lost ones, once unsealed, and print them once: by the
                             current passphrase (a passphrase seal), the shares that unseal it (shamir), or as root
                             (tpm, kms, transit). They are kept once you say that you wrote them down; until then the
                             ones from before open the seal, and after it only the bundles made before. On a cluster
                             run it on each member; on a managed instance the manager replaces them
    rotate-root [--force]    A new root key, with the recovery shares: seal.json's wraps and bootstrap secrets are
                             written again, with new keys for the keyring's rows and the stored secrets, and
                             switched in one rename; the server then moves the rows to the new keys. Refused on a
                             member of a cluster with other live members (each member's seal.json holds the same
                             root key); --force rotates this member's alone, and the rows stay under the keys before
                             until every live member is restored from this one's new recovery bundle
    export-seal FILE         Write the recovery bundle (seal.json, the database identity), mode 0600: it goes
                             with the offline backups; a restore needs it and the recovery shares
    init --from FILE         Restore a recovery bundle on a clean runtime; then unseal --recovery, and rekey
                             to this host's method
    secret put NAME [--file PATH] [--force]
                             Keep a secret by name, once unsealed: a conf selector the conf leaves empty or
                             at CHANGEME (entity-facade/datasource[transactional]@password,
                             llm-facade/endpoint[openai]@api-key), or tls-key/<name> for runtime/cert/<name>.crt.
                             A bootstrap secret goes to seal.json, any other to the SecretValue table. The value
                             is read with echo off, from standard input, or from PATH, and is never printed.
                             A new entity-facade@crypt-pass needs --force; the old one becomes crypt-pass-old
    secret list              The kept secrets' names, kinds (bootstrap or value) and generations, and which of them
                             the server does not use, as the database holds an earlier one than seal.json names, or
                             none at all
    secret rm NAME           Remove a kept secret (not a crypt pass or a datasource password)
    secret accept NAME|all [--yes]
                             After you restored the database from a backup: use the secret it holds, or every one,
                             though seal.json names a later generation. It lists them first, with their dates, and
                             asks; --yes does not ask. On a cluster run it on one member. With the server stopped it
                             works on the database itself, as end-links does
    rotate PURPOSE|all [--emergency] [--force]
                             A new version of a keyring purpose (field, vault-machine, session, pass-handle,
                             email-view, server-grant, bounce-tag, mcp-state; all: each the database holds), active at
                             once; on a member of a cluster pending until every live member loaded it, which their
                             heartbeats see. The version before only decrypts (an encryption key, until the rewrap
                             moves its values) or only verifies for the purpose's lifetime (a signing key);
                             --emergency makes a previous signing key verify nothing from now on, on every member at
                             once; --force makes a pending rotation active without the members that have not loaded it
    retire KEY_ID            Destroy a keyring key a rotation replaced (field.1; System > Security > Keys lists them):
                             its row is deleted. Refused while a value of the database is under it, while a signing
                             key still verifies, and within a day of the rotation. Older backups still hold it
    ssh-host-key status|next|switch
                             Roll the SSH host key: next makes the coming key and shows its fingerprint for the
                             clients' known_hosts, switch makes it the host key at the SSH listener's next bind,
                             status shows both
    keyring-reset PURPOSE|all --accept
                             Accept the loss of the keyring's PURPOSE keys (field, ...) that the database no longer
                             holds: a new active key is made and recorded in seal.json, and values written under
                             the lost keys stay unreadable. Restore the SecretKeyring rows from a backup, or the
                             seal the rows are of from its recovery bundle, instead where there is one. It is the
                             way for a database copied from another server, to be used under this one's seal. No
                             row that does not open is replaced. all: each purpose whose keys the database holds and
                             none opens. With the server stopped it works on the database itself, as end-links does:
                             the way on where the server does not start under this seal. Refused where the rows are
                             under a newer root key than this seal's: restore the seal from its recovery bundle
    listeners                Each listener of the serving server: its state, address, since when and why, its
                             connections, what waits for a restart and its last error, and the services carried
                             on it, each on or off
    factor-recovery          The recoveries of lost second factors that wait for a second administrator, with how the
                             person was verified, and who could approve each (docs/security/Factor-Recovery.md)
    factor-recovery approve ID
                             Approve one in place of a second administrator, only where there is none who could;
                             ask the administrator who started it how they verified the person first
    factor-recovery start USERNAME --verified in-person|video-call|phone-call --note TEXT
                             Recover the second factor of an account that no administrator could recover, such as the
                             only administrator's, after verifying the person yourself; prints the code to hand over,
                             once. The note is kept on the account's audit log
    surface                  The role report (plans/archive/Sealed-Secrets.md 3.9): the build's package, features and
                             what it leaves out, the listeners, the integrations, the key files on disk, the
                             secrets runtime/.env still sets (names only) and the accounts in privileged groups
    listener NAME on|off [--reason TEXT] [--now] [--port N] [--host H] [--access open|login|key]
             [--service S [--service-value V]] [--confirm-public-http] [--confirm-dependents] [--no-persist]
                             Turn a listener (HTTP, HTTPS, gRPC, SSH, SMTP, XMPP, SIP, \"Call media\", TURN) on or
                             off, move it or set SSH's access, as System's Services and ports does: the way back
                             to a server with every listener off (plans/archive/Runtime-Config.md 3.6). Off needs
                             --reason; --now ends its connections at once; kept in runtime/.env unless
                             --no-persist. Plain HTTP on a public address with no trusted proxy, and SSH off
                             under the edge tunnel or the cluster's SSH transport, need their confirmation.
                             --service switches a service carried on the listener instead (HTTPS's dav, mcp,
                             ci-runner; SSH's tui, sftp, git, shell: the names listeners prints), its switch
                             alone, with no --port, --host, --access or --now; --service-value picks what turns
                             it on (true, or dev for agentws)
    end-links [--keys] [--apps] [--phones] [--agents] [--jobs] [--dry-run] --reason TEXT
                             End what was given out, for every account at once: after a restore, on a copy of a
                             database, or in an incident (docs/security/Credentials.md, Ending access). Sessions,
                             share, call and chat links, links to one record, codes, invitations, open
                             replacements of a lost second factor, published calendars, request forms and the
                             tokens of outside agents. --keys adds login and
                             device keys, SSH keys, ingest keys and CI tokens; --apps app passwords and fast
                             tokens; --phones phones, mesh radios and shared devices; --agents pauses agents,
                             --jobs every job. It prints what it leaves, with the option for each kind not
                             asked for. --dry-run counts and changes no record. The run is on the audit log with
                             its counts and reason, and on the security log with its counts; a kind that fails
                             is named, the others go on, and the exit status is 1.
                             With the server stopped it works on the database itself, with no listener, no job
                             and nothing sent out, and is refused while anything else uses that database; on the
                             embedded one a server that is started meanwhile refuses to start
    git-lfs check [REPOSITORY] [--sizes]
                             Check the large files (Git LFS objects) of a git repository, or of every one: which are
                             missing, damaged, not recorded, not needed any more. It reads each whole; --sizes
                             compares the sizes alone. It changes nothing; the exit status is 1 when one is missing
                             or damaged. Run it after a restore (docs/interfaces/Git-Hosting.md, Large files)
    git-lfs move [REPOSITORY] [--dry-run]
                             Move the large files that repositories on disk still have in the database to their
                             directories, as the job move_GitLfsObjects_daily does: each checked before its record
                             changes; to be broken off and run again at any time. Both work with the server stopped too
    bind PATH [--group G] -- COMMAND ...
                             As root: make the operator socket at PATH (root's, mode 0660 with group G or
                             0600) and run COMMAND with it open, for a server that then drops to its own user

  moqui operator status
  moqui operator init --method tpm
  moqui operator rekey --method passphrase
  moqui operator unseal
  moqui operator listener HTTPS on
  moqui operator listener SSH off --reason \"incident 12\" --now
  moqui operator listener HTTPS off --service dav --reason \"incident 12\"
  moqui operator end-links --dry-run --reason \"restored last night's backup\"
  moqui operator git-lfs check
";

const VAULT: &str = "\
moqui vault --server URL --user USERNAME <command>
    A vault client on this machine, against a server's vault services (docs/security/Vaults.md). The vault crypto
    runs here: the key passphrase, your personal key and every vault key stay in this process. Each run signs in
    with your password, and your second factor's code when your account has one; nothing of the sign-in is kept.
    key init               Make your personal vault key: a key passphrase (twice), then its recovery code to keep
    key show               Your personal key's fingerprint
    key check <username>   Compare a user's fingerprint with them by another channel, then store your signed check
    list                   Your vaults
    open <vaultId> [--item ID]
                           Open a vault through its signed member list and list its items, or print one item
    leases [--vault ID]    Leases waiting for your approval and those you asked for, or one vault's leases
    approve <leaseId>      Show what a signed lease names, check the server's lease key once, and approve it here
    What this client accepted of each vault's member list is kept in ~/.config/moqui/vault/state.json, and a server
    that hands back an older one is refused.

  moqui vault --server https://moqui.example.com --user ada key init
  moqui vault --server https://moqui.example.com --user ada open vault-2f9c
  moqui vault --server https://moqui.example.com --user ada approve lease-7d01c2
";

const VERSION: &str = "\
moqui version
    The version, the package this binary was built as (lite, enterprise, maximal, or custom), and every
    feature built in. See docs/Build-Test.md.

  moqui version
  moqui --version
";

/// The command list: groups, one line per command, and the environment variables that select the runtime.
#[must_use]
pub fn overview() -> &'static str {
    OVERVIEW
}

/// The page for one command, or `None` when `name` is not a command.
#[must_use]
pub fn command_help(name: &str) -> Option<&'static str> {
    match name {
        "load" => Some(LOAD),
        "import-snapshot" => Some(IMPORT_SNAPSHOT.as_str()),
        "serve" => Some(SERVE),
        "tui" => Some(TUI),
        "term" => Some(TERM),
        "watch" => Some(WATCH),
        "save-db" => Some(SAVE_DB),
        "load-save" => Some(LOAD_SAVE),
        "lint" => Some(LINT),
        "convert" => Some(CONVERT),
        "types" => Some(TYPES),
        "check" => Some(CHECK),
        "check-js-module" => Some("moqui check-js-module <file>\nInitialize a component library and read its exports with a bounded QuickJS runtime."),
        "refs" => Some(REFS),
        "autodoc" => Some(AUTODOC),
        "surface" => Some(SURFACE),
        "journey" => Some(JOURNEY),
        "lsp" => Some(LSP),
        "dev-cert" => Some("moqui dev-cert [--shared] [--replace] [--rotate]\nPrepare the localhost development certificate without starting a server.\n  --shared   sign it with the per-user dev CA in ~/.mr-moqui, made from this checkout's when there is none (./moq trust-dev-cert)\n  --replace  move an older self-signed runtime/cert/localhost or default pair aside (into cert/replaced-<time>) first\n  --rotate   make a new development root and issuer, then new certificates; trust the new root again"),
        "install" => Some("moqui install [--from DIR] [--with-data] [--force]\nInstall the binary and runtime under ~/.mr-moqui. Use moqui --installed to run it."),
        "embedded" => Some(EMBEDDED),
        "conf" => Some(CONF),
        "models" => Some(MODELS),
        "operator" => Some(OPERATOR),
        "vault" => Some(VAULT),
        "test" => Some(TEST),
        "test-client" => Some(TEST_CLIENT),
        "test-load" => Some(TEST_LOAD),
        "ci-run" => Some(CI_RUN),
        "help" => Some(HELP),
        "version" => Some(VERSION),
        _ => None,
    }
}

/// Help requested by this argument list.
///
/// `help`, `--help`, `-h`, and `-?` are the command list, or one command when the next argument names it.
/// `<command> --help` and `<command> -h` are that command's page. Server options plus `--help` or `-h` are
/// the command list. Anything else is `None`, so the caller runs the command.
///
/// # Errors
///
/// Returns an error when the topic is not a command, or when `help` is given more than one argument.
pub fn help_request(args: &[String]) -> Option<Result<&'static str, Error>> {
    let first = args.first()?.as_str();
    if matches!(first, "help" | "--help" | "-h" | "-?") {
        return Some(topic(args));
    }
    if args.iter().skip(1).any(|arg| arg == "--help" || arg == "-h") {
        if let Some(text) = command_help(first) {
            return Some(Ok(text));
        }
        if is_server_invocation(args) {
            return Some(Ok(OVERVIEW));
        }
        return Some(Err(unknown_command(first)));
    }
    None
}

/// Arguments for a server run: no subcommand, or no arguments at all.
#[must_use]
pub fn is_server_invocation(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        None => true,
        Some(first) if is_known_command(first) => false,
        Some(first) => looks_like_server_option(first),
    }
}

fn is_known_command(name: &str) -> bool {
    matches!(
        name,
        "help"
            | "--help"
            | "-h"
            | "-?"
            | "version"
            | "--version"
            | "load"
            | "import-snapshot"
            | "save-db"
            | "load-save"
            | "lint"
            | "convert"
            | "types"
            | "check"
            | "check-js-module"
            | "refs"
            | "autodoc"
            | "surface"
            | "journey"
            | "lsp"
            | "trust-dev-cert"
            | "dev-cert"
            | "install"
            | "embedded"
            | "models"
            | "test"
            | "test-client"
            | "test-load"
            | "ci-run"
            | "serve"
            | "tui"
            | "term"
            | "watch"
            // the browser terminal's helper (`crate::terminal_helper`), hidden from the help
            | "term-exec"
            | "term-hold"
    )
}

fn looks_like_server_option(arg: &str) -> bool {
    arg.starts_with('-') || arg == "no-run-es" || arg.contains('=')
}

/// Property assignments from a server argument list, in order. A later name replaces an earlier one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerOptions {
    properties: Vec<(String, String)>,
}

impl ServerOptions {
    fn push(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.properties.push((name.into(), value.into()));
    }

    /// The last assignment of `name`, if there was one.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Assign every property. Later names replace earlier ones.
    pub fn apply(&self) {
        for (name, value) in &self.properties {
            moqui_lib::env::set_property(name, value);
        }
    }
}

/// The webroot webapp's HTTP listener's port and switch, and `http-port` (the port of the URLs it writes), by their
/// environment names, which `-p` sets (plans/archive/Conf-Paths.md §1, plans/archive/Runtime-Config.md §3.2).
pub const HTTP_LISTEN_PORT: &str = "moqui_conf__webapp_list__webapp__WEBROOT__http_listen_port";
pub const HTTP_LISTEN_ENABLED: &str = "moqui_conf__webapp_list__webapp__WEBROOT__http_listen_enabled";
pub const HTTP_PORT: &str = "moqui_conf__webapp_list__webapp__WEBROOT__http_port";
/// The webroot webapp's HTTPS listener's port and switch by their environment names, and `https-port` (the port of the
/// URLs it writes and of its redirect to https) as a default of the start, which `--https-port` sets: over the conf files
/// (the dev conf's 8443) and under any other name of it, so a public port kept in `runtime/.env` holds.
pub const HTTPS_LISTEN_PORT: &str = "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port";
pub const HTTPS_LISTEN_ENABLED: &str = "moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled";
pub const HTTPS_PORT_DEFAULT: &str = "moqui_conf_default__webapp_list__webapp__WEBROOT__https_port";

/// Parse server options. This does not start the server or set properties.
///
/// # Errors
///
/// Returns an error for an unknown option, a missing value, a port that does not parse, or a `-D` name
/// that is not an underscore property name.
pub fn parse_server_args(args: &[impl AsRef<str>]) -> Result<ServerOptions, Error> {
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    let mut opts = ServerOptions::default();
    let mut https_port = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index];
        if let Some(value) = equals_value(arg, "port").or_else(|| equals_value(arg, "http-port")) {
            set_http_port(&mut opts, value)?;
        } else if matches!(arg, "-p" | "--port" | "--http-port") {
            let value = next_value(&args, index, arg, "a port number")?;
            set_http_port(&mut opts, value)?;
            index += 1;
        } else if let Some(value) = equals_value(arg, "https-port") {
            https_port = set_https_port(&mut opts, value)?;
        } else if arg == "--https-port" {
            let value = next_value(&args, index, arg, "a port number or off")?;
            https_port = set_https_port(&mut opts, value)?;
            index += 1;
        } else if let Some(value) = equals_value(arg, "conf") {
            require_conf(value)?;
            opts.push("MOQUI_CONF", value);
        } else if arg == "-c" || arg == "--conf" {
            let value = next_value(&args, index, arg, "a file")?;
            require_conf(value)?;
            opts.push("MOQUI_CONF", value);
            index += 1;
        } else if matches!(arg, "no-run-es" | "-no-run-es" | "--no-run-es") {
            opts.push("moqui_conf__search_facade__cluster__run", "false");
        } else if arg == "-D" {
            let token = next_value(&args, index, arg, "name=value")?;
            let (name, value) = split_property(token)?;
            opts.push(name, value);
            index += 1;
        } else if let Some(token) = arg.strip_prefix("-D") {
            let (name, value) = split_property(token)?;
            opts.push(name, value);
        } else {
            return Err(Error::new(format!(
                "moqui: unknown option '{arg}'\nRun 'moqui help' for the command list."
            )));
        }
        index += 1;
    }
    // the redirect to https and the URLs go to the listener, unless the deployment names another port (a proxy's)
    if let Some(port) = https_port {
        opts.push(HTTPS_PORT_DEFAULT, port.to_string());
    }
    Ok(opts)
}

/// `port=N`, `-port=N`, or `--port=N` (and the same for another name). A flag with no `=` is `None`.
fn equals_value<'a>(arg: &'a str, name: &str) -> Option<&'a str> {
    let rest = if let Some(rest) = arg.strip_prefix("--") {
        rest
    } else if let Some(rest) = arg.strip_prefix('-') {
        rest
    } else {
        arg
    };
    rest.strip_prefix(name)?.strip_prefix('=')
}

fn next_value<'a>(args: &'a [&str], index: usize, flag: &str, what: &str) -> Result<&'a str, Error> {
    args.get(index + 1)
        .copied()
        .ok_or_else(|| Error::new(format!("{flag} needs {what}\nRun 'moqui help' for the command list.")))
}

fn require_conf(value: &str) -> Result<(), Error> {
    if value.is_empty() {
        Err(Error::new("conf file is empty"))
    } else {
        Ok(())
    }
}

/// `-p N`: the HTTP listener on, at N, which the URLs name too; `-p off`: the listener off, its port kept (shorthand for
/// the switch, plans/archive/Runtime-Config.md §3.2). An explicit empty or non-numeric port is an error.
fn set_http_port(opts: &mut ServerOptions, raw: &str) -> Result<(), Error> {
    if raw.trim() == "off" {
        opts.push(HTTP_LISTEN_ENABLED, "false");
    } else {
        let port = parse_port(raw)?.to_string();
        opts.push(HTTP_PORT, port.clone());
        opts.push(HTTP_LISTEN_PORT, port);
        opts.push(HTTP_LISTEN_ENABLED, "true");
    }
    Ok(())
}

/// `--https-port N`: the HTTPS listener on, at N, which is answered; `--https-port off`: off, its port kept.
fn set_https_port(opts: &mut ServerOptions, raw: &str) -> Result<Option<u16>, Error> {
    let port = parse_https_port(raw)?;
    match port {
        Some(port) => {
            opts.push(HTTPS_LISTEN_PORT, port.to_string());
            opts.push(HTTPS_LISTEN_ENABLED, "true");
        }
        None => opts.push(HTTPS_LISTEN_ENABLED, "false"),
    }
    Ok(port)
}

fn parse_port(raw: &str) -> Result<u16, Error> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(Error::new("http-port is not a port"));
    }
    raw.parse::<u16>()
        .map_err(|_| Error::new(format!("http-port {raw} is not a port")))
}

/// A port, or `None` for `off`, which turns the HTTPS listener off.
fn parse_https_port(raw: &str) -> Result<Option<u16>, Error> {
    let raw = raw.trim();
    if raw == "off" {
        return Ok(None);
    }
    raw.parse::<u16>()
        .map(Some)
        .map_err(|_| Error::new(format!("https-listen-port {raw} is not a port or off")))
}

fn split_property(token: &str) -> Result<(&str, &str), Error> {
    let Some((name, value)) = token.split_once('=') else {
        return Err(Error::new(format!("-D needs name=value, not '{token}'")));
    };
    if name == "create-or-update" || valid_property(name) {
        return Ok((name, value));
    }
    if name.contains('.') {
        return Err(Error::new(format!(
            "-D {name}: use the underscore form of the property name ({})",
            name.replace('.', "_")
        )));
    }
    Err(Error::new(format!("-D {name}: not a valid property name")))
}

fn valid_property(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// An argument list that names no command.
pub fn unknown_command(name: &str) -> Error {
    Error::new(format!(
        "usage: moqui [command] [args...]\nmoqui: unknown command '{name}'\nRun 'moqui help' for the command list."
    ))
}

/// A known command with the wrong arguments. The message is that command's usage line.
pub fn command_usage(command: &str) -> Error {
    let synopsis = match command {
        "load" => "moqui load [name=value ...]",
        "import-snapshot" => IMPORT_SNAPSHOT.split("\n\n").next().unwrap_or_default(),
        "save-db" => "moqui save-db <cluster-dir> <dump-file>",
        "load-save" => "moqui load-save <cluster-dir> <dump-file>",
        "lint" => "moqui lint [file | --screens | --report-defaults | --entities | --groovy <dir> ...]",
        "convert" => "moqui convert --groovy [--write] <dir> ...",
        "types" => "moqui types [--out dir]",
        "autodoc" => "moqui autodoc [--out DIR] [--kinds k,...] [--components c,...] [--packages p,...] [--include-source] [--templates DIR] [--clean]",
        "surface" => "moqui surface <component> [--out DIR] [--check | --write | --grade DIR] [--project DIR | --java DIR]",
        "serve" => "moqui serve [options]",
        "test" => "moqui test [component ...] [options]",
        "test-client" => "moqui test-client [component | path ...] [options]",
        "browser-worker" => {
            "moqui browser-worker --listen ADDR (--token-file FILE | --token-env NAME) [--max-sessions N] [--chromium PATH] [--temp DIR] [--with-parent]"
        }
        "test-load" => "moqui test-load [component | path] [--script Name] [options]",
        "journey" => "moqui journey run | record | gate | upgrade [options]",
        "ci-run" => "moqui ci-run [register | poll] [options]",
        "tui" => {
            "moqui tui [--path PATH] [--user NAME] [--serve] [--ascii] [--no-color] [--keys SCHEME] [--snapshot PATH [--size WxH]] [--agent] [--server URL [--forget]]"
        }
        "help" => "moqui help [command]",
        "version" => "moqui version",
        "conf" => "moqui conf env [--names] [text]",
        "models" => "moqui models list | fetch <id> | verify [--remove] [<id>] | remove <id> | hardware [--json]",
        "operator" => {
            "moqui operator status | init [--method M | --take-shares | --from FILE] | unseal [--recovery] | seal \
             | rekey --method M [--recovery] | recovery-shares | rotate-root [--force] | export-seal FILE | secret put NAME [--file PATH] [--force] | secret list \
             | secret rm NAME | secret accept NAME|all [--yes] | rotate PURPOSE|all [--emergency] [--force] | retire KEY_ID | keyring-reset PURPOSE|all --accept | ssh-host-key status|next|switch | factor-recovery [approve ID | start USERNAME --verified HOW --note TEXT] | listeners | listener NAME on|off [--reason TEXT] [--now] [--port N] [--host H] \
             [--access M] [--service S [--service-value V]] [--confirm-public-http] [--confirm-dependents] \
             [--no-persist] | end-links [--keys] [--apps] [--phones] [--agents] [--jobs] [--dry-run] --reason TEXT \
             | git-lfs check [REPOSITORY] [--sizes] | git-lfs move [REPOSITORY] [--dry-run] \
             [--socket PATH | --files]"
        }
        "vault" => "moqui vault --server URL --user USERNAME key init | key show | key check <username> | list | open <vaultId>",
        "embedded" => {
            "moqui embedded info | list | diff [<set>/<path>] | extract [<runtime dir>] | checksum [--env] [<part>...] \
             | unpack [<program>...]"
        }
        _ => "moqui [command] [args...]",
    };
    let help = if command_help(command).is_some() {
        format!("moqui help {command}")
    } else {
        "moqui help".to_string()
    };
    Error::new(format!("usage: {synopsis}\nRun '{help}' for details."))
}

fn topic(args: &[String]) -> Result<&'static str, Error> {
    if args.len() > 2 {
        return Err(command_usage("help"));
    }
    match args.get(1).map(String::as_str) {
        None => Ok(OVERVIEW),
        Some(name) => command_help(name).ok_or_else(|| {
            Error::new(format!(
                "moqui: unknown command '{name}'\nRun 'moqui help' for the command list."
            ))
        }),
    }
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
