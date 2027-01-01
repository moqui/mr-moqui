/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

/*
 * Assist in the /qapps shell (plans/archive/LLM-A2A-Assist.md 4.11; the server's contract is docs/ai/Assist.md): moqui.assist, the
 * drawer of the agent that works the user's own screens. It holds
 *   - the store: a pure reducer of a conversation (assist.snapshot from GET conversation, assist.apply for each run event:
 *     text deltas and chunks by (messageId, part, offset), sequence gaps that ask for a catch-up, idempotence, the card
 *     lifecycles of approvals, questions and hand-offs, messages queued while a run works), and assist.threadRows, what
 *     the thread draws;
 *   - the transport: the run's event stream (SSE over fetch with Last-Event-ID, opened only while a run is active and the
 *     tab visible), the catch-up through events.json, polling when the stream cannot be had, the AgentRun signals of the
 *     notification socket;
 *   - follow: the agent's ui.* events applied by the follow owner (follow.applies, follow.locate over merged qvt names with
 *     the section entry index, static repeated names, dialogs, list rows and headers), the page state each turn carries
 *     (follow.unsaved: never a secret, hidden, password or file field; capped), contextVersion raised by the user's own
 *     navigation, and the hand-off (the filled form with Save marked, the user's save reported through moqui.onFormAnswer);
 *   - safePath, the one path check of the client (the server is the authority), the / commands and @ mentions, record chips
 *     and the Markdown of the thread with remote images as placeholders;
 *   - 13.14: attachments and dictation in the composer, Edit and Cancel of queued messages, suggested prompts, the context
 *     meter, response actions, Save as skill, the Memory and My skills panes, and the pure part of the inline text actions of
 *     m-rich-text (textActionParams, proposalEdit, applyTextProposal); a feature whose call answers 501 or 404 goes away;
 *   - the components: m-assist-button (the header), m-shell-assist (one right q-drawer) and m-assist-body (all that is in it,
 *     held in a teleport that moves it into a float while Assist is undocked, plans/archive/Terminal-Fancy.md §10.5),
 *     m-assist-thread, m-assist-markdown, m-assist-card, m-assist-composer, m-assist-history, m-assist-tasks,
 *     m-assist-memory, m-assist-skills and m-assist-skill-editor; the card of its workers is js/WebrootAssistWorkers.js.
 *
 * Loaded after WebrootChat.js and before WebrootVue.qvt.js (qapps.xml): its components are in moqui.qvtComponents, which
 * WebrootVue.qvt.js registers (and precompiles into WebrootVue.qvt.render.js); loaded later, they go through
 * qvt.registerLate. The shell root calls moqui.assist.start(root) once mounted. Its tests are
 * test/client/WebrootAssist.spec.js: nothing here touches the page until start.
 */
// hemp: webroot:outline/AssistDrawer
(function (root) {
    "use strict";

    const moqui = root.moqui;
    const reactive = (obj) => (root.Vue && root.Vue.reactive ? root.Vue.reactive(obj) : obj);

    // the transition parameters a page state never carries, as the screen context leaves them out
    const META_FIELDS = ["moquiFormName", "moquiPageValues", "moquiSessionToken", "_isMulti", "pageIndex", "orderByField", "lastStandalone", "formListFindId"];
    // the widgets that never follow and are never sent
    const CLOSED_TYPES = ["hidden", "password", "file"];
    // what a card and a canvas write's confirmation say of the characters nobody sees, each marked in its place: how many
    // and which; empty for none
    const hiddenSaid = (hidden, labels) => !hidden ? "" : (hidden.count === 1 ? labels.hiddenOne : labels.hiddenMany.replace("{count}", hidden.count)) + ": " + hidden.names;
    const PAUSED = ["TASK_STATE_INPUT_REQUIRED", "TASK_STATE_AUTH_REQUIRED"];
    const ENDED = ["TASK_STATE_COMPLETED", "TASK_STATE_FAILED", "TASK_STATE_CANCELED", "TASK_STATE_REJECTED"];
    const DEFAULT_LIMITS = { maxMessageChars: 64000, maxForms: 20, maxFormValues: 100, maxValueChars: 4000, maxAttachmentBytes: 10485760, maxAttachments: 5,
        attachmentTypes: ["text/*", "application/json", "application/pdf", "image/png", "image/jpeg", "image/gif", "image/webp", "application/xml"],
        maxTextActionChars: 8000, maxAudioBytes: 10485760 };
    // the media types a browser leaves empty for some text files, by extension
    const TEXT_TYPES = { md: "text/markdown", markdown: "text/markdown", csv: "text/csv", tsv: "text/tab-separated-values", txt: "text/plain", log: "text/plain",
        json: "application/json", xml: "application/xml", yaml: "text/yaml", yml: "text/yaml" };
    const TEXT_ACTIONS = ["rewrite", "shorten", "translate", "grammar"];
    // the answer's text a response action puts in its screen's URL, at most (a GET of the quick-create frame)
    // where an answer's text waits for the quick-create frame of a response action (never in its URL: access logs)
    const RESPONSE_TEXT_KEY = "moqui.assist.responseText";
    const escapeHtml = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
    const DEFAULT_SECRETS = { contains: ["password", "passwd", "token", "secret", "credential", "salt"], endsWith: ["key"], names: [] };
    const CHIP_RE = /\[\[record:([^:\]|\n]+):([^\]|\n]+)(?:\|([^\]\n]*))?\]\]/g;
    const TAG_FOR = 8000;
    // The mark of what is out of Assist's reach wherever it is (plans/archive/Terminal-Fancy.md §10.7, D18): Assist's
    // own body, docked in the drawer or floated (data-assist-self="assist"), and a terminal's element in a pane or a
    // float ("terminal"). A form or a dialog inside an element with the attribute is never read, filled or followed,
    // whatever assistReach lists.
    const SELF = "[data-assist-self]";
    const MAX_CHIPS = 5;
    // how often the drawer asks the device again for its speech to text model (a download in the shell's Speech dialog)
    const DEVICE_RECHECK_MS = 5000;
    // After a reading, or the name alone, this long the next turn is taken without the name (a follow-up).
    const FOLLOW_MS = 8000;

    const assist = {
        labels: { assist: "Assist", askAssist: "Ask {name}", newConversation: "New conversation", history: "History", tasks: "Tasks",
            send: "Send", stop: "Stop", close: "Close", undock: "Undock", private: "Private", placeholder: "Ask {name} — / for commands, @ for records", approve: "Approve",
            editInScreen: "Edit in screen", acceptAll: "Accept all", reviewInEditor: "Review", reject: "Reject", rejectWith: "Reject with feedback", feedback: "What should {name} do instead?",
            preview: "Preview effects", previewNote: "a slower simulation", risk: "Risk", riskFrom: "says skill", previewHidden: "(hidden)", arguments: "Arguments",
            hiddenOne: "1 hidden character in this", hiddenMany: "{count} hidden characters in this",
            editArguments: "Edit arguments", approveEdited: "Approve as edited", terminalUnavailable: "The terminal is not available on this page", queued: "Queued", sending: "Sending", notSent: "Not sent",
            retry: "Retry", followHere: "Follow here", followingElsewhere: "Following in another tab", followOn: "Follow on this page",
            skip: "Skip", handoff: "{name} filled the form. Review it, then Save.", handoffSaved: "Saved", handoffFailed: "The save was refused; fix it and Save again",
            letAssistSave: "Let {name} save it", returnEdited: "{name} saves what it proposed; Save the form yourself to keep your edits.", saveAnyway: "{name} saves its values",
            working: "Working", waitingApproval: "Waiting for your approval", waitingAnswer: "Waiting for your answer", waitingHandoff: "Waiting for your save", waitingWorker: "Waiting for a worker agent", waitingWatch: "Waiting for a change", wokenByWatch: "Started by a change it watches for", waitingCommand: "Waiting for the command to end", judgeLoading: "Loading the model that judges",
            thought: "Thought", step: "step", steps: "steps", tokens: "tokens", seconds: "s", cost: "cost", conflict: "changed since this was proposed",
            reviewAgain: "Review again", show: "Show", opened: "{name} opened", filled: "{name} filled", heldUnsaved: "{name} went on, and your page stays here: it has changes you have not saved",
            editUnsaved: "This page has changes you have not saved. Save or clear them, then choose Edit in screen again.", noConversations: "No conversations",
            searchConversations: "Search conversations", archive: "Archive", restore: "Restore", archived: "Archived", waiting: "Waiting for you", running: "Running", watching: "Watching for changes", outsideAgent: "An agent of another program", failed: "Failed", recentlyDone: "Recently done",
            open: "Open", answer: "Answer", continueRun: "Continue", stopRun: "Stop", copy: "Copy", image: "Image", unavailable: "Assist is not available",
            empty: "Ask about this page, or tell {name} what to do.", earlier: "Earlier messages", recommended: "recommended", other: "Other",
            commands: "Commands", help: "/new starts a conversation, /tier fast|balanced|thorough picks the tier, /skill <name> asks for a skill, /help shows this.",
            adminHelp: "Admin: /prompt, /tools, /skills, /context, /usage.", tier: "Thinking", agent: "Agent", menu: "More", expired: "Expired",
            approved: "Approved", rejected: "Rejected", executed: "Done", executing: "Running", unknownOutcome: "Outcome unknown", reverted: "Reverted", handedOff: "Handed to you", decided: "Decided",
            toolAsk: "Let {name} change {title} in this conversation?", toolAskOnce: "Let {name} change {title} this once?", toolAllow: "Allow",
            toolReaders: "Who sees it", toolOutside: "Outside", toolUnknown: "Who else sees it could not be told, so each change asks.",
            landingInto: "lands on", landingCommits: "Commits", landingSigned: "the merge commit is signed as git is set up", landingUnsigned: "the merge commit is not signed", landingMessage: "Message of the merge commit",
            landingSpecs: "Specs that ran on exactly what lands", landingLive: "What goes live", landingGit: "Git runs on this machine with the merge, in", landingOthers: "Changes that are not committed stay as they are, and no spec ran with them, in",
            landingDecides: "Decides security, or what runs", landingRuns: "Runs on this machine once landed", landingRest: "Other files", landingMore: "Show the other files", landingNotWhole: "Files that are not shown whole here", landingWhole: "All of it, in", landingNotRun: "Hooks that are not run, as the merge commit is made beside the tree, in", landingOlder: "older commits are not listed", landingNoPush: "Nothing is pushed.", landingFiles: "Files",
            landingClean: "Clean build", landingCleanBuild: "Build clean and run the specs", landingCleanStop: "Stop", landingCleanNo: "No clean build here",
            landingCleanAbout: "The server builds moqui from what lands, itself, in a volume that no command of the agent's had, and runs these specs on it: some minutes, and some 17 GB of disk while it runs.",
            landingCleanPassed: "Built clean, and the specs passed on it", landingCleanFailed: "Built clean; not every spec passed or ran", landingCleanStopped: "Stopped", landingCleanError: "Not built",
            toolPage: "On", toolOtherPage: "This is not the page you are on.", toolHiddenPage: "A value of its page is hidden, so it cannot be told whether it is the page you are on.", toolPreview: "What it would change, as the tool says", toolDetails: "Details", toolDetailsMore: "Details, more than is said above: {names}", toolAgain: "With your edit it would change more than the values you edited, so look again.",
            fromDefault: "default", fromPage: "from the page", fromReplaceable: "from the page, unless the screen sets another", fromScreen: "set by the screen",
            fromDefaultOrScreen: "default, unless the screen sets another", fromMaybeScreen: "not given; the screen may set it", fromPageOnly: "of the page, which the screen may go by",
            fromAddress: "from the page's address", fromPassword: "a password", fromHidden: "posted with it", fromAsItWas: "as the page had it",
            toolStays: "It failed after its change was made, and that stays. Look at it before you ask for it again.",
            takeBack: "Take back", takeBackNote: "Undoes what this step changed, but for what someone changed since", takenBack: "You took it back",
            toolGrants: "{name} may change without asking", toolGrantEnd: "End",
            errorTitle: "Something went wrong", nothingWaiting: "Nothing waiting", up: "Helpful", down: "Not helpful",
            canvas: "Canvas", backToPage: "Back to the page", showCanvas: "Show canvas", closeCanvas: "Close the canvas", loading: "Loading",
            adjust: "Ask {name} to change this canvas", adjustSend: "Adjust", canvasProblems: "The canvas reported", canvasUpdating: "Updating the canvas",
            canvasFailed: "The canvas could not be loaded", canvasWriteCanceled: "Not saved: the write was not confirmed",
            canvasWriteTitle: "Save with {transition}?", canvasWriteNone: "No parameters",
            externalTitle: "Open this link?", externalNote: "The answer's link carries data in its address, which goes to {host}:", externalOpen: "Open",
            attach: "Attach", attachFile: "Attach a file", fromFiles: "From Files", findFile: "Find a file by name", noFiles: "No matching files",
            openSource: "Open source", partialDocument: "Partial view", sourceChanged: "This document changed or is no longer available.", shareTab: "Share this tab with Assist", shareTabNote: "One picture, which you see first",
            shareTabNone: "This browser cannot share a tab", remove: "Remove", attachTooMany: "At most {n} files", attachTooBig: "{name} is larger than {size}",
            attachType: "{name}: this kind of file cannot be attached", attachFailed: "{name} was not attached", uploading: "Uploading",
            waitUploads: "Wait for the files to upload",
            noAgentHere: "There is no general agent for you here. An agent that a page has a button for is asked from that page.",
            dictate: "Dictate", stopDictation: "Stop dictation", transcribing: "Transcribing",
            listen: "Listen for {name}", stopListening: "Stop listening", listeningFor: "Listening for \u201c{name}\u201d", listenGoOn: "Listening: go on",
            listenHeard: "Heard something\u2026", listenSpeaking: "Speaking\u2026", listenFailed: "The microphone could not be opened to listen",
            listenNamed: "Heard \u201c{name}\u201d: go on", listenHearing: "Hearing you\u2026",
            dictationFailed: "The dictation did not work", readAloud: "Read aloud", stopReading: "Stop reading", readFailed: "The answer could not be read aloud", edit: "Edit", cancel: "Cancel", save: "Save", canceled: "Canceled",
            contextUsed: "Context used", estimated: "estimated", suggested: "Suggested", download: "Download as Markdown",
            summarizeEarlier: "Summarize earlier messages", summarizeNext: "Earlier messages will be summarized with your next message.",
            undo: "Undo",
            saveSkill: "Save as skill", skill: "Skill", skillSaved: "Saved", drafting: "Drafting", back: "Back", memory: "Memory",
            mySkills: "My skills", constitution: "Constitution / Rules", remember: "{name} may remember what I ask", onlyConversation: "Only for this conversation",
            memoryNote: "{name} still uses what it remembers when this is off.", addMemory: "Add a memory", memoryText: "Remember…",
            memoryDays: "Days (empty: always)", forget: "Forget", remembered: "Remembered", forgotten: "Forgotten", lessonKept: "Lesson kept for", until: "until", lessons: "Lessons", noMemories: "Nothing remembered",
            noSkills: "No skills of your own", retire: "Retire", share: "Share for review", shared: "Shared", noLessons: "No lessons",
            deleteLesson: "Delete", textActions: "Assist", rewrite: "Rewrite", shorten: "Shorten", translate: "Translate", grammar: "Fix grammar",
            replace: "Replace", insertBelow: "Insert below", discard: "Discard", language: "Language", translateAgain: "Translate again",
            filterAll: "All", thisRecord: "This record", filterRunning: "Running", filterWaiting: "Waiting", rename: "Rename",
            attachRecord: "Attach to this record", detachRecord: "Detach from its record", exportMarkdown: "Export as Markdown",
            showMore: "Show more", aboutRecord: "About a record", chat: "Chat", openInPage: "Open in page", backToChat: "Back to chat", proposing: "{name} is writing", textEmpty: "No text to work on",
            textTooLong: "At most {n} characters", learned: "learned",
            settings: "Settings…", settingsTitle: "Assist settings",
            settingsName: "Your assistant's name", settingsNameNote: "What you call your assistant. Its replies use it from your next conversation.",
            contextShort: "this model's window is less than the {n} tokens this assistant needs",
            settingsTurns: "Turns allowed", settingsTurnsDefault: "Default ({n})",
            settingsScreens: "How Assist sees screens", settingsScreensText: "Text", settingsScreensPage: "Page", settingsScreensAuto: "Automatic",
            settingsScreensNote: "Text is a rendering of its own and takes the fewest tokens. Page is the page you have open, as you see it. Automatic is Text, and Page where a screen has no text form.",
            settingsTurnsNote: "The steps a request may take before Assist asks whether to go on. More lets it finish larger tasks, and can cost more.",
            settingsNote: "Applies to Assist in the browser and the terminal from the next message, and to a run at work from its next step, as a change of its mode does. Tools turned off leave the tool list at the next conversation. An authorization turned off is that one grant: what another of your grants opens (such as the same screens in another app) stays open. MCP, A2A and chat agents keep your full access.",
            settingsGeneral: "General", settingsTools: "Tools", settingsPermissions: "Permissions", settingsAuthorizations: "Authorizations",
            settingsFilter: "Filter", settingsCount: "{on} on · {off} off", settingsAllOn: "Turn all on", settingsAllOff: "Turn all off",
            settingsLocked: "Locked", settingsDeny: "Denied: read-only", settingsMembers: "Members", settingsPattern: "pattern",
            settingsFrom: "From", settingsEmpty: "Nothing here", settingsFailed: "The change was not saved",
            settingsCanvasExternal: "Canvases may show other sites' content", settingsAppliesTo: "Applies to", settingsSurfaceDrawer: "the browser drawer", settingsSurfaceTui: "the terminal" },

        // ---- ids and names (test/client/WebrootAssist.spec.js) ----

        // a random id of letters and digits with a prefix: the tab's clientId, a message's clientMessageId
        newId(prefix) {
            const random = Math.random().toString(36).slice(2, 10) + Math.random().toString(36).slice(2, 6);
            return (prefix || "") + Date.now().toString(36) + random;
        },
        // the tab's id, made once and kept in sessionStorage (each tab its own; a reload keeps it)
        clientIdOf(storage) {
            let id = null;
            try { id = storage ? storage.getItem("moqui.assist.clientId") : null; } catch (err) { id = null; }
            if (id && /^[A-Za-z0-9_.:-]{1,100}$/.test(id)) return id;
            id = assist.newId("tab-");
            try { if (storage) storage.setItem("moqui.assist.clientId", id); } catch (err) { /* without storage the id lasts as long as the page */ }
            return id;
        },
        // Whether a field of a gathered form is opted out of AI (design-people PE-21): every field of a form in an ai-opt-out section
        // or screen (aiOffAll), else a name in its aiOff list, or that name with a multi row's _<n> or a find's _op, _from and the like.
        isAiOff(form, name) {
            if (!form || !name) return false;
            if (form.aiOffAll) return true;
            const text = String(name);
            return (form.aiOff || []).some((off) => text === off || (text.startsWith(off + "_") && /^(\d+|op|not|ic|from|thru|period|poffset|pdate)$/.test(text.slice(off.length + 1))));
        },
        // Screen opt-out also covers actions in menus and dialogs rendered outside the screen element.
        pageAiOff(doc) {
            return !!(doc && doc.querySelector && doc.querySelector('[data-ai-opt-out="screen"]'));
        },
        // Whether a field's value never leaves the browser: its name in lower case contains a secret word, ends with one of the
        // endings, or is one of the names (bootstrap.secretFields; the server drops them too).
        isSecret(name, secretFields) {
            const secrets = secretFields || DEFAULT_SECRETS;
            const lower = String(name || "").toLowerCase();
            if (!lower) return false;
            return (secrets.contains || []).some((word) => lower.indexOf(String(word).toLowerCase()) >= 0) ||
                (secrets.endsWith || []).some((end) => lower.endsWith(String(end).toLowerCase())) ||
                (secrets.names || []).some((other) => String(other).toLowerCase() === lower);
        },

        // ---- safePath: the one path check of the client ----

        // A path the agent asked the page to go to (ui.navigate) or a link of the thread: under /apps or /qapps, no scheme or host,
        // no .., //, backslash, whitespace or control character (also once decoded), and flat parameters with plain names and
        // string, number or boolean values. Answers {ok, path, url, parameters} with url the /qapps address (linkBase), or
        // {ok: false, error}. The server checks what the agent may open; this keeps the page from going anywhere else.
        safePath(path, parameters, options) {
            const opts = options || {};
            const linkBase = opts.linkBase || "/qapps";
            const fail = (error) => ({ ok: false, error });
            if (path === null || path === undefined || path === "") return fail("no path");
            let text = String(path);
            if (text.charAt(0) !== "/") return fail("not a path from the root");
            if (/[\s\\\u0000-\u001f\u007f]/.test(text)) return fail("whitespace, a backslash or a control character");
            if (text.indexOf("://") >= 0 || text.indexOf("//") >= 0) return fail("a scheme or a host");
            let query = "";
            const cut = text.search(/[?#]/);
            if (cut >= 0) {
                if (text.charAt(cut) === "#") return fail("an anchor");
                query = text.slice(cut + 1);
                text = text.slice(0, cut);
                if (query.indexOf("#") >= 0) return fail("an anchor");
            }
            let decoded;
            try { decoded = decodeURIComponent(text); } catch (err) { return fail("not a valid path"); }
            if (/[\s\\\u0000-\u001f\u007f]/.test(decoded) || decoded.indexOf("//") >= 0) return fail("whitespace, a backslash or a control character");
            if (decoded.split("/").some((part) => part === ".." || part === "." || part.indexOf("..") === 0)) return fail("a .. segment");
            if (/^\/[^/]*:/.test(decoded) || /(javascript|data|vbscript|mailto|file):/i.test(decoded)) return fail("a scheme");
            const head = decoded.split("/")[1] || "";
            if (head !== "apps" && head !== "qapps") return fail("not an application screen");
            const params = {};
            const addParam = (key, value) => {
                if (!/^[A-Za-z0-9_.-]{1,100}$/.test(key)) return "a parameter name that is not plain";
                if (value === null || value === undefined || value === "") return null;
                if (typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean") return "a parameter that is not flat";
                const valueText = String(value);
                if (/[\u0000-\u001f\u007f]/.test(valueText)) return "a control character in a parameter";
                params[key] = valueText;
                return null;
            };
            if (query) {
                const pairs = query.split("&").filter((pair) => pair);
                for (let i = 0; i < pairs.length; i++) {
                    const eq = pairs[i].indexOf("=");
                    let key;
                    let value;
                    try {
                        key = decodeURIComponent((eq < 0 ? pairs[i] : pairs[i].slice(0, eq)).replace(/\+/g, " "));
                        value = eq < 0 ? "" : decodeURIComponent(pairs[i].slice(eq + 1).replace(/\+/g, " "));
                    } catch (err) { return fail("a query that does not decode"); }
                    const problem = addParam(key, value);
                    if (problem) return fail(problem);
                }
            }
            if (parameters !== null && parameters !== undefined) {
                if (typeof parameters !== "object" || Array.isArray(parameters)) return fail("parameters that are not an object");
                const keys = Object.keys(parameters);
                if (keys.length > 50) return fail("too many parameters");
                for (let i = 0; i < keys.length; i++) {
                    const problem = addParam(keys[i], parameters[keys[i]]);
                    if (problem) return fail(problem);
                }
            }
            const firstEnd = text.indexOf("/", 1);
            const rest = firstEnd < 0 ? "" : text.slice(firstEnd);
            const screenPath = "/apps" + rest;
            const search = Object.keys(params).map((key) => encodeURIComponent(key) + "=" + encodeURIComponent(params[key])).join("&");
            return { ok: true, path: screenPath, url: linkBase + rest + (search ? "?" + search : ""), parameters: params };
        },

        // ---- / commands and @ mentions ----

        commands: ["new", "skill", "tier", "help"],
        adminCommands: ["prompt", "tools", "skills", "context", "usage"],
        // A composer text that is a command: {name, arg}, a known name only (admin commands for an admin); else null, and the
        // text is sent as it is (a pasted /apps path is a message).
        parseCommand(text, options) {
            const match = /^\/([a-z]+)(?:\s+([\s\S]*))?$/.exec(String(text || "").trim());
            if (!match) return null;
            const name = match[1];
            const admin = !!(options && options.admin);
            if (assist.commands.indexOf(name) < 0 && !(admin && assist.adminCommands.indexOf(name) >= 0)) return null;
            const arg = (match[2] || "").trim();
            if (assist.modes && assist.modes.commands.indexOf(name) >= 0) return assist.modes.parse(name, arg);
            if (name === "tier") {
                const tier = arg.toLowerCase();
                return ["fast", "balanced", "thorough"].indexOf(tier) >= 0 ? { name, arg: tier } : { name, arg: "", error: "fast, balanced or thorough" };
            }
            if (name === "skill" && !arg) return { name, arg: "", error: "a skill name" };
            return { name, arg };
        },
        // The @ the caret is in: {start, end, query} when the text before the caret has an @ at its start or after a space with
        // no space after it, else null.
        mentionAt(text, caret) {
            const value = String(text || "");
            const end = caret === undefined || caret === null ? value.length : Math.max(0, Math.min(Number(caret), value.length));
            const before = value.slice(0, end);
            const at = before.lastIndexOf("@");
            if (at < 0) return null;
            if (at > 0 && !/\s/.test(before.charAt(at - 1))) return null;
            const query = before.slice(at + 1);
            if (/\s/.test(query) || query.length > 60) return null;
            return { start: at, end, query };
        },
        // The text with the mention replaced by the chosen row: a record (a palette row with recordEntity and recordId) as its
        // record chip, anything else as @ and its title. {text, caret} after the inserted text and a space.
        insertMention(text, mention, row) {
            const value = String(text || "");
            if (!mention || !row) return { text: value, caret: value.length };
            const label = String(row.title || row.label || row.recordId || "").replace(/[[\]|\n]/g, " ").replace(/\s+/g, " ").trim();
            const inserted = row.recordEntity && row.recordId ? "[[record:" + row.recordEntity + ":" + row.recordId + (label ? "|" + label : "") + "]]" :
                "@" + (row.agentId || row.name || label);
            const out = value.slice(0, mention.start) + inserted + " " + value.slice(mention.end);
            return { text: out, caret: mention.start + inserted.length + 1 };
        },

        // ---- record chips and the thread's Markdown ----

        // The text as segments: plain {text}, or {chip: {entityName, id, label, url}} for a record chip. A chip is drawn only
        // when the chip map (the server's, by "Entity:id") holds it, with the map's url and label; else it is its label as text.
        // own: the user's own message, whose chips are drawn without a link.
        segments(text, chipMap, own) {
            const value = String(text || "");
            const map = chipMap || {};
            const out = [];
            let last = 0;
            const push = (piece) => {
                if (!piece) return;
                const prev = out[out.length - 1];
                if (prev && prev.text !== undefined) prev.text += piece; else out.push({ text: piece });
            };
            value.replace(CHIP_RE, (whole, entityName, id, label, offset) => {
                push(value.slice(last, offset));
                last = offset + whole.length;
                const key = entityName + ":" + id;
                const known = map[key];
                if (known || own) out.push({ chip: { entityName, id, label: (known && known.label) || label || id, url: known && known.url ? known.url : null } });
                else push(label || id);
                return whole;
            });
            push(value.slice(last));
            return out;
        },
        // The chips of a text as Markdown: a known chip a link to its url (marked as a chip), else its label.
        chipsToMarkdown(text, chipMap) {
            return assist.segments(text, chipMap, false).map((segment) => {
                if (segment.text !== undefined) return segment.text;
                const label = segment.chip.label.replace(/[[\]]/g, "");
                return segment.chip.url ? "[" + label + "](" + segment.chip.url + ' "assist-chip")' : label;
            }).join("");
        },
        // The host of an absolute URL, "" for none: after any user and password, without the port.
        hostOf(url) {
            const match = /^(?:[a-z][a-z0-9+.-]*:)?\/\/([^/?#]*)/i.exec(String(url || "").trim());
            if (!match) return "";
            const host = match[1].slice(match[1].lastIndexOf("@") + 1);
            return (host.charAt(0) === "[" ? host.slice(0, host.indexOf("]") + 1) : host.split(":")[0]).toLowerCase();
        },
        // Whether an external link carries data past its host and path: a query, a fragment, or a user and password. A model
        // the conversation's text steered can put the conversation's data there (SEC-AI-04), so such a link shows its whole
        // address and opens only on the user's OK.
        externalCarries(url) {
            const match = /^(?:[a-z][a-z0-9+.-]*:)?\/\/([^/?#]*)([^?#]*)(.*)$/i.exec(String(url || "").trim());
            return !!match && (match[1].indexOf("@") >= 0 || match[3].length > 0);
        },
        // Ask before opening an external link that carries data (externalCarries), showing its whole address; resolves true
        // on the user's OK.
        confirmExternal(url) {
            const vm = moqui.webrootVue;
            const open = vm && vm.$q && vm.$q.dialog ? (o) => vm.$q.dialog(o) : root.Quasar && root.Quasar.Dialog ? (o) => root.Quasar.Dialog.create(o) : null;
            if (!open) return Promise.resolve(false);
            const esc = (text) => String(text == null ? "" : text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
            const message = "<div>" + esc(assist.labels.externalNote.replace("{host}", assist.hostOf(url))) + "</div>"
                + "<div class=\"q-mt-sm\" style=\"word-break: break-all\" data-assist-external-url>" + esc(url) + "</div>";
            return new Promise((resolve) => {
                open({ title: esc(assist.labels.externalTitle), message, html: true, persistent: true,
                    ok: { label: assist.labels.externalOpen, color: "primary", unelevated: true, noCaps: true }, cancel: { label: assist.labels.cancel, flat: true, noCaps: true } })
                    .onOk(() => resolve(true)).onCancel(() => resolve(false)).onDismiss(() => resolve(false));
            });
        },
        // Images of the HTML as placeholders with the host, never fetched; an image of this site's own path stays. srcset,
        // video, audio, picture and source go (DOMPurify's options below remove what is left).
        imagePlaceholders(html, strict) {
            const escapeHtml = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
            const attr = (tag, name) => {
                const match = new RegExp("\\s" + name + "\\s*=\\s*(\"([^\"]*)\"|'([^']*)'|([^\\s>]+))", "i").exec(tag);
                return match ? (match[2] !== undefined ? match[2] : match[3] !== undefined ? match[3] : match[4]) : "";
            };
            return String(html || "").replace(/<img\b[^>]*>/gi, (tag) => {
                const src = attr(tag, "src").replace(/&amp;/g, "&");
                const alt = attr(tag, "alt");
                if (!strict && assist.siteImage(src) && !/\ssrcset\s*=/i.test(tag))
                    return '<img src="' + escapeHtml(src) + '" alt="' + escapeHtml(alt) + '">';
                const host = assist.hostOf(src) || (src.indexOf("data:") === 0 ? "data" : "");
                return '<span class="m-assist-image" data-assist-image="' + escapeHtml(host) + '">' + escapeHtml(assist.labels.image) +
                    (alt ? ": " + alt : "") + (host ? " (" + escapeHtml(host) + ")" : "") + "</span>";
            });
        },
        // The thread's HTML cleaned: DOMPurify (purify, its options below) to a fragment, then on the cleaned DOM
        // (assist.cleanTree) every image that is not this site's own path a placeholder and every URL-bearing attribute that
        // is not a link's checked href or a site image's src removed. A <image> or an SVG image the parser made into
        // something else is caught here too, as it is the DOM that is walked, not the text.
        // With strict (a canvas's Markdown, which the agent wrote and data fills) no image of any kind and no link but a
        // checked path of the apps is kept.
        sanitize(purify, html, doc, strict) {
            const page = doc || root.document;
            const fragment = purify.sanitize(String(html || ""), Object.assign({}, assist.purifyOptions, { RETURN_DOM_FRAGMENT: true }));
            assist.cleanTree(fragment, page, strict);
            const box = page.createElement("div");
            box.appendChild(fragment);
            return box.innerHTML;
        },
        // whether an image source is a static image of this site (shown as it is), as the canvas's image rule
        // (WebrootAssistCanvas.js canvas.siteImage) and SEC-AI-03: /..., no //, no .., no whitespace, backslash, query or
        // fragment, not under a screen, a transition or a call of the apps (a GET of one would run it with the user's
        // cookie), and an image's extension; or a rich-text image (/richTextImage/<id>)
        siteImage(src) {
            const text = String(src || "");
            if (/^\/richTextImage\/[A-Za-z0-9_-]+$/.test(text)) return true;
            if (text.charAt(0) !== "/" || text.charAt(1) === "/" || /[\s\\?#]/.test(text) || /^\/[^/]*:/.test(text) || text.indexOf("..") >= 0) return false;
            if (/^\/(apps|qapps|rest|assist|vapps|s1|e1|m1)(\/|$)/i.test(text)) return false;
            return /\.(png|jpe?g|gif|svg|webp|ico)$/i.test(text);
        },
        cleanTree(node, doc, strict) {
            const urlAttrs = ["src", "srcset", "href", "xlink:href", "action", "formaction", "poster", "background", "data", "cite", "longdesc", "lowsrc",
                "dynsrc", "ping", "manifest", "codebase", "archive", "usemap", "icon", "profile"];
            Array.from(node.querySelectorAll("*")).forEach((el) => {
                const tag = String(el.tagName || "").toLowerCase();
                if (tag === "img" && (strict || !assist.siteImage(el.getAttribute("src")) || el.hasAttribute("srcset"))) {
                    const src = el.getAttribute("src") || "";
                    const host = assist.hostOf(src) || (src.indexOf("data:") === 0 ? "data" : "");
                    const alt = el.getAttribute("alt") || "";
                    const span = doc.createElement("span");
                    span.className = "m-assist-image";
                    span.setAttribute("data-assist-image", host);
                    span.textContent = assist.labels.image + (alt ? ": " + alt : "") + (host ? " (" + host + ")" : "");
                    el.parentNode.replaceChild(span, el);
                    return;
                }
                Array.from(el.attributes).forEach((attr) => {
                    const name = attr.name.toLowerCase();
                    const value = String(attr.value || "").trim();
                    if (name.indexOf("on") === 0) { el.removeAttribute(attr.name); return; }
                    if (urlAttrs.indexOf(name) < 0 && name.indexOf(":") < 0) return;
                    const keep = strict ? (tag === "a" && name === "href" && /^\/(?!\/)/.test(value) && assist.safePath(value, null).ok)
                        : (tag === "a" && name === "href" && (/^\/(?!\/)/.test(value) || /^https?:\/\//i.test(value))) || (tag === "img" && name === "src");
                    if (!keep) el.removeAttribute(attr.name);
                });
            });
        },
        // what DOMPurify keeps of the thread's HTML
        purifyOptions: { ADD_ATTR: ["target"], FORBID_TAGS: ["style", "form", "input", "button", "textarea", "select", "video", "audio", "source", "picture",
            "iframe", "object", "embed", "svg", "math"], FORBID_ATTR: ["style", "srcset", "poster", "background"],
            // an id or a name in the text gets a prefix, so it names no element or variable of the page (OWASP ASVS 3.2.3)
            SANITIZE_NAMED_PROPS: true },
        // The HTML of an assistant text, before DOMPurify: Markdown (moqui.markdown.render on Marked) with record chips from the
        // chip map; a path link only when safePath takes it (then through the shell, data-md-link); an external link with its
        // host, in a new tab; a link the server marked invented (answer.references), a mail, anchor or relative link as text;
        // images as placeholders.
        renderMarkdown(marked, text, options) {
            const opts = options || {};
            const invented = (opts.invented || []).map((item) => String(item));
            const linkBase = opts.linkBase || "/qapps";
            const plain = "#assist-plain";
            const resolveLink = (href, info) => {
                if (info && info.image) return { href };
                const target = String(href || "").trim();
                if (invented.some((item) => item && (target === item || target.indexOf(item) >= 0))) return { href: plain, external: false };
                if (/^(https?:)?\/\//i.test(target)) {
                    if (opts.strict || !/^https?:\/\//i.test(target)) return { href: plain, external: false };
                    // a link that carries data shows its whole address and asks before it opens (onClick, SEC-AI-04)
                    if (assist.externalCarries(target)) {
                        return { href: target, external: true, className: "m-assist-external m-assist-external-data", title: target.slice(0, 500) };
                    }
                    return { href: target, external: true, className: "m-assist-external", title: assist.hostOf(target) };
                }
                if (target.charAt(0) === "/") {
                    const checked = assist.safePath(target, null, { linkBase });
                    return checked.ok ? { href: checked.url, external: false } : { href: plain, external: false };
                }
                return { href: plain, external: false };
            };
            const source = assist.chipsToMarkdown(text, opts.chips);
            // the model never needs raw HTML: it is shown as text
            const out = moqui.markdown.render(marked, source, { resolveLink, escapeHtml: true });
            const html = out.html
                // a chip link: the title carries the mark
                .replace(/<a href="([^"]*)" title="assist-chip"([^>]*)>/g, '<a href="$1" class="m-assist-chip"$2>')
                .replace(/<a href="#assist-plain"[^>]*>([\s\S]*?)<\/a>/g, "$1");
            return assist.imagePlaceholders(html, opts.strict);
        },

        // ---- the store: a conversation and its run events ----

        isPaused(state) { return PAUSED.indexOf(state) >= 0; },
        // a run paused for its user; one that waits for a command (wait) or this page (page) goes on by itself, and its stream with it
        waitsForUser(run) { return !!run && assist.isPaused(run.state) && ["AgpsWait", "wait", "AgpsPage", "page", "AgpsWorker", "worker", "AgpsWatch", "watch"].indexOf(run.pauseKind) < 0; },
        isEnded(state) { return ENDED.indexOf(state) >= 0; },
        emptyState() {
            return { conversationId: null, title: "", agentId: null, items: [], results: {}, output: {}, judgeLoading: false, runs: {}, activeRunId: null, seq: {}, floor: {},
                approvals: {}, questions: {}, handoffs: {}, grants: [], queued: [],
                // the tasks its runs gave to workers, and for a worker's own thread the conversation it was opened from (js/WebrootAssistWorkers.js)
                tasks: [], openedFrom: null, live: {}, references: {}, notes: [], chips: [],
                follow: { clientId: null, contextVersion: 0, following: false }, followHeld: false, contextVersion: 0, hasEarlier: false, status: "",
                canvas: null, canvasDraft: null, context: null, memory: null, summarizeNext: false,
                // the mode chosen, those there are, what the server was told, and the conversation's plan (js/WebrootAssistModes.js)
                mode: "manual", modes: null, modeTold: "manual", modeUnsent: false, modePosting: false, modeSeq: 0, runMode: {}, plan: null, plans: {},
                // whether it is private: as the server has it, and as chosen before the first message (js/WebrootAssistPrivate.js)
                privacy: null, privateNew: false, privatePosting: false,
                // what was said aloud besides the messages: as the server has it, and since it was read (js/WebrootAssistLive.js)
                spoken: [], saidNow: [],
                // this very conversation: what answers after another took its place is not for it
                key: {} };
        },
        // the store's view of a run (the conversation's activeRun and runs shape, and what run.state, usage and run.done add)
        runOf(state, runId) {
            if (!runId) return null;
            if (!state.runs[runId]) state.runs[runId] = { runId, state: null, statusId: null, inputTokens: 0, outputTokens: 0 };
            return state.runs[runId];
        },
        itemOf(state, messageId, role, runId) {
            let item = state.items.find((other) => other.messageId === messageId);
            if (!item && role) {
                item = { messageId, seq: null, role, runId: runId || null, clientMessageId: null, parts: [], feedback: null, local: null };
                state.items.push(item);
            }
            return item;
        },
        // The text part a streamed (messageId, part) writes: the part-th text part of the message (the stream numbers from 0,
        // the stored parts from 1), made when it is not there yet.
        textPartOf(state, messageId, part, runId) {
            const item = assist.itemOf(state, messageId, "assistant", runId);
            const texts = item.parts.filter((other) => other.kind === "text");
            const index = Math.max(0, Number(part) || 0);
            while (texts.length <= index) {
                const made = { part: item.parts.length + 1, kind: "text", text: "", done: false };
                item.parts.push(made);
                texts.push(made);
            }
            return texts[index];
        },
        // Text at an offset: only what goes past the text already there is added. Answers false when the offset is past
        // the end (a delta that came before the text it follows).
        appendAt(part, offset, text) {
            const at = Number(offset) || 0;
            const have = part.text.length;
            if (at > have) return false;
            const piece = String(text || "");
            if (at + piece.length > have) part.text += piece.slice(have - at);
            return true;
        },
        stepOf(state, toolCallId) {
            for (let i = 0; i < state.items.length; i++) {
                const found = state.items[i].parts.find((part) => part.kind === "tool-call" && part.toolCallId === toolCallId);
                if (found) return found;
            }
            return null;
        },

        // A conversation as GET conversation answers it (docs/ai/Assist.md), merged into the state: the server's items, runs,
        // cards and follow owner, the messages of this tab not answered yet kept at the end. ctx {clientId}. A run first seen
        // here replays from its start (the reducer is idempotent) with its ui.* events at or below its lastEventSeq never applied
        // (a reload never replays a page action); a run the tab streams keeps its place, and its cards that an event later than the
        // answer brought or changed (a read that was under way meanwhile).
        snapshot(state, json, ctx) {
            const data = json || {};
            const conversation = data.conversation || {};
            if (state.conversationId && conversation.conversationId && state.conversationId !== conversation.conversationId) Object.assign(state, assist.emptyState());
            const liveId = state.activeRunId;
            const keepLocal = state.items.filter((item) => !item.messageId);
            const keepLive = state.items.filter((item) => item.messageId && state.activeRunId && item.runId === state.activeRunId);
            state.conversationId = conversation.conversationId || state.conversationId;
            state.title = conversation.title || state.title || "";
            state.agentId = conversation.agentId || state.agentId;
            state.hasEarlier = !!data.hasEarlier;
            // the context meter (the conversation's last model call) and the memory gates
            // the user asked the next run to summarize the earlier messages (POST summarize); the run takes it
            if (conversation.summarizeNext !== undefined) state.summarizeNext = !!conversation.summarizeNext;
            if (conversation.context !== undefined) state.context = conversation.context || null;
            else if (data.context !== undefined) state.context = data.context || null;
            if (data.grants !== undefined) state.grants = data.grants || [];
            if (data.memory) state.memory = assist.memoryOf(data.memory);
            else if (conversation.memoryCreate !== undefined) state.memory = assist.memoryOf(Object.assign({}, state.memory, { conversation: conversation.memoryCreate, effective: null }));
            const items = (Array.isArray(data.items) ? data.items : []).map((item) => ({ messageId: item.messageId ? String(item.messageId) : null,
                seq: item.seq, role: item.role, runId: item.runId ? String(item.runId) : null, clientMessageId: item.clientMessageId || null,
                parts: (item.parts || []).map((part) => Object.assign({}, part, part.kind === "text" ? { text: String(part.text || ""), done: true } : {})),
                feedback: item.feedback || null, local: null, chips: item.chips || null }));
            // a streaming message the server does not list yet (or lists with less text) stays as the stream made it
            keepLive.forEach((live) => {
                const stored = items.find((item) => item.messageId === live.messageId);
                if (!stored) items.push(live);
                else live.parts.forEach((part, index) => {
                    const other = stored.parts[index];
                    if (part.kind === "text" && other && other.kind === "text" && part.text.length > other.text.length) { other.text = part.text; other.done = part.done; }
                });
            });
            const results = {};
            items.forEach((item) => item.parts.forEach((part) => {
                if (part.kind === "tool-result" && part.toolCallId) results[part.toolCallId] = { status: part.isError ? "failed" : "done", isError: !!part.isError, text: part.text || "", name: part.name, brief: part.brief || "", images: part.images || [] };
            }));
            const pending = data.pending || {};
            const queued = (pending.queued || []).map((entry) => ({ inputId: entry.inputId, clientMessageId: entry.clientMessageId || null, text: entry.text || "",
                receivedDate: entry.receivedDate || null }));
            const known = {};
            items.forEach((item) => { if (item.clientMessageId) known[item.clientMessageId] = true; });
            queued.forEach((entry) => { if (entry.clientMessageId) known[entry.clientMessageId] = true; });
            state.items = items.concat(keepLocal.filter((item) => !known[item.clientMessageId]));
            state.results = Object.assign({}, keepLive.length ? state.results : {}, results);
            state.queued = queued;
            const runs = {};
            (data.runs || []).forEach((run) => { if (run && run.runId) runs[run.runId] = Object.assign({}, state.runs[run.runId], run); });
            const active = data.activeRun && data.activeRun.runId ? data.activeRun : null;
            if (active) runs[active.runId] = Object.assign({}, state.runs[active.runId], runs[active.runId], active);
            state.runs = runs;
            const activeId = active ? String(active.runId) : null;
            if (activeId && state.seq[activeId] === undefined) {
                state.seq[activeId] = 0;
                state.floor[activeId] = Number(active.lastEventSeq) || 0;
            }
            state.activeRunId = activeId;
            const byId = (list, key, status) => {
                const out = {};
                (list || []).forEach((card) => { if (card && card[key]) out[card[key]] = Object.assign({ status }, card); });
                return out;
            };
            const withLater = (cards, before) => {
                if (!activeId || activeId !== liveId) return cards;
                const told = Number(active.lastEventSeq) || 0;
                Object.keys(before).forEach((key) => {
                    const by = before[key].cameBy;
                    if (by && by.runId === activeId && by.seq > told) cards[key] = before[key];
                });
                return cards;
            };
            state.approvals = withLater(byId(pending.approvals, "approvalId", "pending"), state.approvals);
            // a decided approval comes on its tool call: drawn collapsed into its status
            items.forEach((item) => item.parts.forEach((part) => {
                const decided = part.kind === "tool-call" && part.approval && part.approval.approvalId ? part.approval : null;
                if (decided && !state.approvals[decided.approvalId]) state.approvals[decided.approvalId] = Object.assign({ toolCallId: part.toolCallId }, decided);
            }));
            state.questions = withLater(byId(pending.questions, "questionId", "open"), state.questions);
            // a watch keeps what its handoff.started gave (the page, the form, the values, the tab) beside the server's
            const handoffs = byId(pending.handoffs, "handoffId", "watching");
            Object.keys(handoffs).forEach((key) => {
                const before = state.handoffs[key];
                if (!before) return;
                Object.keys(before).forEach((field) => { if (handoffs[key][field] === null || handoffs[key][field] === undefined) handoffs[key][field] = before[field]; });
            });
            state.handoffs = withLater(handoffs, state.handoffs);
            assist.takeCanvas(state, data.canvas);
            if (data.follow) {
                state.follow = { clientId: data.follow.clientId || null, contextVersion: Number(data.follow.contextVersion) || 0,
                    following: !!data.follow.clientId && data.follow.clientId === (ctx && ctx.clientId) };
                state.contextVersion = Math.max(Number(state.contextVersion) || 0, state.follow.contextVersion);
            }
            if (assist.modes) assist.modes.snapshot(state, data, ctx);
            if (assist.privacy) assist.privacy.snapshot(state, data);
            if (assist.workers) assist.workers.snapshot(state, data);
            if (assist.talk) assist.talk.snapshot(state, data);
            state.status = assist.statusOf(state);
            return state;
        },
        // the turn's (or retry's) answer: the message is the run's, or queued for the active one; the tab owns follow
        turnAnswered(state, clientMessageId, json, ctx) {
            const data = json || {};
            if (data.conversationId) state.conversationId = String(data.conversationId);
            const item = state.items.find((other) => !other.messageId && other.clientMessageId === clientMessageId);
            if (item) { item.local = data.queued ? "queued" : null; item.runId = data.runId ? String(data.runId) : null; item.error = null; }
            if (data.follow) {
                state.follow = { clientId: data.follow.clientId || null, contextVersion: Number(data.follow.contextVersion) || 0,
                    following: !!data.follow.clientId && data.follow.clientId === (ctx && ctx.clientId) };
                state.contextVersion = Math.max(Number(state.contextVersion) || 0, state.follow.contextVersion);
            }
            if (data.runId) {
                const runId = String(data.runId);
                const run = assist.runOf(state, runId);
                if (!data.queued || !state.activeRunId) {
                    if (data.state && !run.state) { run.state = data.state; run.statusId = data.statusId || null; }
                    if (!assist.isEnded(run.state)) state.activeRunId = runId;
                    if (state.seq[runId] === undefined) { state.seq[runId] = 0; state.floor[runId] = 0; }
                }
            }
            state.status = assist.statusOf(state);
            return state;
        },
        // a message of this tab before the server answers it, with the files attached to it (POST attachments' answers)
        addOutgoing(state, clientMessageId, text, files) {
            const parts = [{ part: 1, kind: "text", text: String(text || "") }];
            (files || []).forEach((file) => parts.push({ part: parts.length + 1, kind: file.document ? "document" : "file", attachmentId: file.document ? null : String(file.attachmentId), ref: file.ref || null,
                fileName: file.fileName || file.name || "", mediaType: file.mediaType || "", size: Number(file.size) || 0, image: file.image || null }));
            state.items.push({ messageId: null, seq: null, role: "user", runId: null, clientMessageId, parts, feedback: null, local: "sending",
                documents: (files || []).filter((file) => file.document).map((file) => file.document),
                attachmentIds: (files || []).filter((file) => !file.document).map((file) => String(file.attachmentId)) });
            return state;
        },
        turnFailed(state, clientMessageId, error) {
            const item = state.items.find((other) => !other.messageId && other.clientMessageId === clientMessageId);
            if (item) { item.local = "failed"; item.error = error || null; }
            return state;
        },

        // One event of a run's stream or catch-up ({seq, type, payload}; seq null for a live one) applied to the state. ctx
        // {clientId, followOn}. A stored event at or below the run's last sequence changes nothing; one past the next answers
        // a gap and changes nothing (the caller catches up from events.json). Returns the effects for the caller:
        //   {kind: "gap", runId, after}   read the stored events after that sequence
        //   {kind: "follow", runId, event} a ui.* or handoff.started event this tab applies to the page
        //   {kind: "refresh"}             read the conversation again (a card or input it cannot place)
        //   {kind: "paused" | "ended", runId}  the stream ends; open it again after the user acts (paused)
        apply(state, runId, event, ctx) {
            const effects = [];
            if (!event || !event.type) return effects;
            const id = String(runId || "");
            const seq = event.seq === null || event.seq === undefined ? null : Number(event.seq);
            if (seq !== null && !isNaN(seq)) {
                const last = Number(state.seq[id]) || 0;
                if (seq <= last) return effects;
                if (seq > last + 1) { effects.push({ kind: "gap", runId: id, after: last }); return effects; }
                state.seq[id] = seq;
            }
            const p = event.payload || {};
            const run = assist.runOf(state, id);
            const type = event.type;
            // the event that a card is as of, for a snapshot from before it
            const came = (card) => { if (card && seq !== null) card.cameBy = { runId: id, seq }; };
            switch (type) {
                // what a worker of this run does now, live
                case "worker.step": if (assist.workers) assist.workers.stepped(state, p); break;
                // a worker started, ended, asks the user something or goes on, or what it left was sent: its card is read with the conversation
                case "worker.started":
                case "worker.ended":
                case "worker.waiting":
                case "worker.working":
                case "worker.sent":
                    effects.push({ kind: "refresh" });
                    break;
                case "run.state": {
                    run.state = p.state || run.state;
                    run.statusId = p.statusId || run.statusId;
                    run.pauseKind = p.pauseKind || null;
                    run.pauseRef = p.pauseRef || null;
                    if (p.errorCode) run.errorCode = p.errorCode;
                    if (p.reason) run.reason = p.reason;
                    if (assist.isEnded(run.state)) {
                        if (state.activeRunId === id) state.activeRunId = null;
                        assist.endStreaming(state, id);
                        effects.push({ kind: "ended", runId: id });
                    } else {
                        if (!state.activeRunId) state.activeRunId = id;
                        if (assist.waitsForUser(run)) effects.push({ kind: "paused", runId: id });
                    }
                    break;
                }
                case "run.done": {
                    run.done = { state: p.state, result: p.result || null, errorCode: p.errorCode || null };
                    if (p.state) run.state = p.state;
                    if (p.errorCode) run.errorCode = p.errorCode;
                    if (state.activeRunId === id) state.activeRunId = null;
                    assist.endStreaming(state, id);
                    effects.push({ kind: "ended", runId: id });
                    break;
                }
                case "error": run.errorCode = p.code || run.errorCode; run.errorText = p.message || run.errorText; break;
                case "message.start": {
                    const item = assist.itemOf(state, String(p.messageId), p.role || "assistant", id);
                    if (!item.runId) item.runId = id;
                    item.streaming = true;
                    break;
                }
                case "text.delta":
                case "text.chunk": {
                    if (!p.messageId) break;
                    const part = assist.textPartOf(state, String(p.messageId), p.part, id);
                    const item = assist.itemOf(state, String(p.messageId));
                    item.streaming = true;
                    part.done = false;
                    // a delta before the text it follows waits for the stored chunk; a stored chunk past the end is lost text
                    if (!assist.appendAt(part, p.offset, p.text) && type === "text.chunk") effects.push({ kind: "refresh" });
                    break;
                }
                case "part.done": {
                    if (!p.messageId) break;
                    const part = assist.textPartOf(state, String(p.messageId), p.part, id);
                    part.done = true;
                    if (Number(p.length) > part.text.length) effects.push({ kind: "refresh" });
                    break;
                }
                case "step.restart": {
                    const item = assist.itemOf(state, String(p.messageId));
                    if (item) item.parts.forEach((part) => { if (part.kind === "text") { part.text = ""; part.done = false; } });
                    delete state.live[p.messageId];
                    break;
                }
                case "reasoning.delta": {
                    const live = state.live[p.messageId] || (state.live[p.messageId] = { reasoning: "", args: "" });
                    live.reasoning += String(p.text || "");
                    break;
                }
                case "reasoning.summary": {
                    const item = assist.itemOf(state, String(p.messageId), "assistant", id);
                    if (!item.parts.some((part) => part.kind === "reasoning" && part.text === p.text)) item.parts.push({ part: item.parts.length + 1, kind: "reasoning", text: String(p.text || "") });
                    delete state.live[p.messageId];
                    break;
                }
                case "tool.args": {
                    const live = state.live[p.messageId] || (state.live[p.messageId] = { reasoning: "", args: "" });
                    if (p.name) live.tool = p.name;
                    live.args += String(p.text || "");
                    break;
                }
                case "tool.call": {
                    const item = assist.itemOf(state, String(p.messageId), "assistant", id);
                    if (!assist.stepOf(state, p.toolCallId)) item.parts.push({ part: item.parts.length + 1, kind: "tool-call", toolCallId: p.toolCallId, name: p.name, title: p.title || null,
                        arguments: typeof p.arguments === "string" ? p.arguments : JSON.stringify(p.arguments || {}), classification: p.classification || null, status: "running" });
                    if (state.live[p.messageId]) { state.live[p.messageId].args = ""; state.live[p.messageId].tool = null; }
                    break;
                }
                case "tool.result": {
                    state.results[p.toolCallId] = { status: p.status || (p.isError ? "failed" : "done"), isError: !!p.isError, text: p.text || "", name: p.name, brief: p.brief || "", images: p.images || [] };
                    delete state.output[p.toolCallId];
                    state.judgeLoading = false;
                    const step = assist.stepOf(state, p.toolCallId);
                    if (step) step.status = p.status || (p.isError ? "failed" : "done");
                    break;
                }
                // the last line a tool printed while it works: shown under its step in place of the one before, never stored
                case "tool.output": {
                    if (p.toolCallId && !state.results[p.toolCallId]) state.output[p.toolCallId] = String(p.line || "");
                    break;
                }
                // the model that judges in Auto-approve is loaded before it judges this call: the status line says so
                case "auto.loading": {
                    state.judgeLoading = !!p.loading;
                    break;
                }
                case "input.folded": {
                    const index = state.queued.findIndex((entry) => entry.inputId === p.inputId);
                    if (index < 0) { effects.push({ kind: "refresh" }); break; }
                    const entry = state.queued.splice(index, 1)[0];
                    const local = state.items.findIndex((item) => !item.messageId && item.clientMessageId && item.clientMessageId === entry.clientMessageId);
                    if (local >= 0) state.items.splice(local, 1);
                    state.items.push({ messageId: "input:" + entry.inputId, seq: null, role: "user", runId: id, clientMessageId: entry.clientMessageId,
                        parts: [{ part: 1, kind: "text", text: entry.text }], feedback: null, local: null });
                    break;
                }
                // a fact the agent kept: "Remembered: … [Forget]"; a lesson it proposed
                case "memory.saved": {
                    const key = "memory:" + p.memoryId;
                    if (p.memoryId && !state.notes.some((note) => note.key === key)) {
                        state.notes.push({ key, memoryId: String(p.memoryId), remembered: String(p.text || ""), forgotten: false });
                    }
                    break;
                }
                case "lesson.proposed": {
                    const key = "lesson:" + p.lessonId;
                    if (p.lessonId && !state.notes.some((note) => note.key === key)) {
                        state.notes.push({ key, lessonId: String(p.lessonId), lesson: String(p.text || ""), anchor: String(p.anchor || "") });
                    }
                    break;
                }
                case "usage": {
                    run.inputTokens = (Number(run.inputTokens) || 0) + (Number(p.input) || 0);
                    run.outputTokens = (Number(run.outputTokens) || 0) + (Number(p.output) || 0);
                    if (p.cost !== null && p.cost !== undefined) run.cost = (Number(run.cost) || 0) + Number(p.cost);
                    break;
                }
                case "compaction": run.compactions = (Number(run.compactions) || 0) + 1; break;
                case "answer.references": {
                    const list = Array.isArray(p.invented) ? p.invented : p.invented ? [p.invented] : [];
                    state.references[p.messageId] = (state.references[p.messageId] || []).concat(list.map((item) => (item && typeof item === "object" ? item.href || item.text || "" : String(item))));
                    break;
                }
                case "answer.chips": {
                    // the record chips of a reply, built by the server from the records a tool showed (the same map a conversation read gives)
                    const item = state.items.find((one) => one.messageId && one.messageId === p.messageId);
                    if (item && p.chips && typeof p.chips === "object" && !Array.isArray(p.chips)) item.chips = Object.assign({}, item.chips || {}, p.chips);
                    break;
                }
                case "approval.requested": {
                    if (!p.approvalId) break;
                    const before = state.approvals[p.approvalId];
                    state.approvals[p.approvalId] = Object.assign({}, before, p, { status: p.status || "pending" });
                    came(state.approvals[p.approvalId]);
                    break;
                }
                case "approval.decided": {
                    const card = state.approvals[p.approvalId];
                    const status = p.status || ({ approve: "approved", reject: "rejected", edit: "handed-off", expire: "expired" })[p.decision] || "decided";
                    if (card) Object.assign(card, { status, decision: p.decision, feedback: p.feedback || card.feedback || null, handoffId: p.handoffId || card.handoffId || null,
                        decisionChannel: p.channel || card.decisionChannel || null, local: null });
                    else state.approvals[p.approvalId] = { approvalId: p.approvalId, toolCallId: p.toolCallId, status, decision: p.decision, runId: id,
                        decisionChannel: p.channel || null, targetKind: p.targetKind || null, targetName: p.targetName || null };
                    came(state.approvals[p.approvalId]);
                    break;
                }
                // a call of a screen's tool that kept what undoes it
                case "approval.takeBack": {
                    const card = state.approvals[p.approvalId];
                    if (card) card.takeBack = p.takeBack || null;
                    break;
                }
                case "question.asked": {
                    if (!p.questionId) break;
                    state.questions[p.questionId] = Object.assign({ runId: id, status: "open" }, state.questions[p.questionId], p,
                        p.kind === "budget" && !p.options ? { options: (p.choices || ["continue", "stop"]).map((label) => ({ label })) } : {}, { status: "open" });
                    came(state.questions[p.questionId]);
                    break;
                }
                case "question.answered": {
                    Object.keys(state.questions).forEach((key) => {
                        const card = state.questions[key];
                        if ((p.questionId && key === p.questionId) || (p.toolCallId && card.toolCallId === p.toolCallId)) { card.status = "answered"; card.answer = p.answer !== undefined ? p.answer : p.continue; came(card); }
                    });
                    break;
                }
                case "handoff.started": {
                    if (!p.handoffId) break;
                    state.handoffs[p.handoffId] = Object.assign({ runId: id }, state.handoffs[p.handoffId], p, { status: "watching" });
                    came(state.handoffs[p.handoffId]);
                    if (assist.follow.applies(state, id, event, ctx)) effects.push({ kind: "follow", runId: id, event });
                    break;
                }
                case "handoff.done": {
                    const card = state.handoffs[p.handoffId];
                    if (card) Object.assign(card, { status: p.outcome || "saved", outcome: p.outcome, messages: p.messages || null, savedValues: p.values || null });
                    came(card);
                    break;
                }
                case "canvas.delta": {
                    // a write_ui program as it streams: a whole one is drawn as it comes, a patch shows "updating"
                    const draft = state.canvasDraft;
                    const offset = Number(p.offset) || 0;
                    if (offset === 0 || !draft || draft.messageId !== p.messageId || draft.index !== p.index) {
                        if (offset === 0) state.canvasDraft = { messageId: p.messageId, index: p.index, patch: !!p.patch, text: String(p.text || "") };
                    } else if (draft.text.length === offset) draft.text += String(p.text || "");
                    if (state.canvasDraft && !state.canvasDraft.patch) effects.push({ kind: "canvas" });
                    break;
                }
                case "canvas.open": {
                    assist.takeCanvas(state, p);
                    state.canvasDraft = null;
                    effects.push({ kind: "canvas" });
                    break;
                }
                case "artifact.update": break;
                case "ui.navigate":
                case "ui.fill":
                case "ui.dialog":
                case "ui.focus":
                case "ui.highlight": {
                    if (assist.follow.applies(state, id, event, ctx)) effects.push({ kind: "follow", runId: id, event });
                    else if (seq !== null && seq > (Number(state.floor[id]) || 0)) assist.addChip(state, event);
                    break;
                }
                // what the agent asks of the user's page: for the tab that was asked (js/WebrootAssistPage.js)
                case "page.request": if (assist.page && assist.page.mine(state, id, event, ctx)) effects.push({ kind: "follow", runId: id, event }); break;
                default: break;
            }
            if (assist.modes) effects.push(...assist.modes.apply(state, id, event));
            state.status = assist.statusOf(state);
            return effects;
        },
        // The conversation's canvas (GET conversation's canvas, a canvas.open payload): a newer version replaces it; the same one
        // keeps what this tab did with it (shown or hidden, the values it has).
        takeCanvas(state, canvas) {
            if (!canvas || !canvas.artifactId) { state.canvas = null; return state; }
            const before = state.canvas;
            const same = before && before.artifactId === String(canvas.artifactId);
            if (same && Number(before.version) > Number(canvas.version)) return state;
            state.canvas = Object.assign({}, canvas, { artifactId: String(canvas.artifactId), version: Number(canvas.version) || 0,
                program: String(canvas.program || ""), problems: Array.isArray(canvas.problems) ? canvas.problems : [], closed: !!canvas.closed,
                state: canvas.state && typeof canvas.state === "object" ? canvas.state : {},
                hidden: same && Number(before.version) === Number(canvas.version) ? !!before.hidden : false });
            return state;
        },
        // What the canvas draws now: the program streaming in (a whole one) while write_ui streams, else the stored one.
        canvasView(state) {
            const canvas = state.canvas;
            const draft = state.canvasDraft;
            if (draft && !draft.patch) return { program: draft.text, streaming: true, title: canvas ? canvas.title : "", version: canvas ? canvas.version + 1 : 1,
                artifactId: canvas ? canvas.artifactId : "", kind: "openui", state: canvas ? canvas.state : {} };
            if (!canvas || canvas.closed) return null;
            return { program: canvas.program, streaming: false, title: canvas.title, version: canvas.version, artifactId: canvas.artifactId,
                kind: canvas.kind || "openui", state: canvas.state || {}, updating: !!draft };
        },
        // the messages of a run that ended stream no more
        endStreaming(state, runId) {
            state.output = {};
            state.judgeLoading = false;
            state.items.forEach((item) => {
                if (item.runId !== runId) return;
                item.streaming = false;
                item.parts.forEach((part) => { if (part.kind === "text") part.done = true; });
            });
            Object.keys(state.live).forEach((key) => {
                const item = state.items.find((other) => other.messageId === key);
                if (!item || item.runId === runId) delete state.live[key];
            });
        },
        // A page action this tab did not apply, as a chip: "Assist opened Orders [Show]", "Assist filled Name". At most MAX_CHIPS,
        // the newest last; a navigation replaces the chips before it.
        addChip(state, event) {
            const p = event.payload || {};
            let chip = null;
            if (event.type === "ui.navigate" && p.path) {
                chip = { key: "nav:" + (event.seq || ""), kind: "navigate", label: p.title || p.path, path: p.path, parameters: p.parameters || {} };
                state.chips = [];
            } else if (event.type === "ui.fill") chip = { key: "fill:" + (event.seq || "") + ":" + p.field, kind: "fill", label: p.label || p.field || "" };
            else if (event.type === "ui.dialog" && p.open) chip = { key: "dialog:" + (event.seq || ""), kind: "dialog", label: p.title || p.id || "" };
            if (!chip) return;
            state.chips.push(chip);
            if (state.chips.length > MAX_CHIPS) state.chips.splice(0, state.chips.length - MAX_CHIPS);
        },
        // the one status line: what the active run is doing or waits for
        statusOf(state) {
            const run = state.activeRunId ? state.runs[state.activeRunId] : null;
            if (!run) return "";
            const labels = assist.labels;
            if (assist.isPaused(run.state)) {
                if (run.pauseKind === "AgpsApproval" || run.pauseKind === "approval" || run.state === "TASK_STATE_AUTH_REQUIRED") return labels.waitingApproval;
                if (run.pauseKind === "AgpsHandoff" || run.pauseKind === "handoff") return labels.waitingHandoff;
                if (run.pauseKind === "AgpsWorker" || run.pauseKind === "worker") return assist.workers && assist.workers.asksUser(state) ? labels.workerAsks : labels.waitingWorker;
                if (run.pauseKind === "AgpsPage" || run.pauseKind === "page") return labels.working;
                if (run.pauseKind === "AgpsWatch" || run.pauseKind === "watch") return labels.waitingWatch;
                if (!assist.waitsForUser(run)) return labels.waitingCommand;
                return labels.waitingAnswer;
            }
            if (state.judgeLoading) return labels.judgeLoading;
            const live = Object.keys(state.live).map((key) => state.live[key]).find((entry) => entry.tool);
            return live ? labels.working + ": " + live.tool : labels.working;
        },
        // the follow owner and page version a call answered (turn, follow, context, decide): this tab's version is at least it
        takeFollow(state, follow, clientId) {
            const own = clientId !== undefined ? clientId : (moqui.assist && moqui.assist.clientId);
            state.follow = { clientId: follow.clientId || null, contextVersion: Number(follow.contextVersion) || 0,
                following: !!follow.clientId && follow.clientId === own };
            state.contextVersion = Math.max(Number(state.contextVersion) || 0, state.follow.contextVersion);
            return state;
        },
        // the version of the page this tab reports next (its own navigation raised it)
        nextContextVersion(state) {
            state.contextVersion = Math.max(Number(state.contextVersion) || 0, Number(state.follow && state.follow.contextVersion) || 0) + 1;
            return state.contextVersion;
        },

        // The rows of the thread, in order: user messages (a local one with its status), an assistant message's text,
        // reasoning ("Thought") and step rows (each tool call with its result), the run's done line after its last message, and
        // the queued messages and notes at the end. A tool message is not a row: its result is on its step.
        threadRows(state) {
            const rows = [];
            const lastOfRun = {};
            const woken = {};
            state.items.forEach((item, index) => { if (item.runId) lastOfRun[item.runId] = index; });
            const doneRow = (runId) => {
                const run = state.runs[runId];
                if (!run || !assist.isEnded(run.state) || state.activeRunId === runId) return;
                const tokens = (Number(run.inputTokens) || 0) + (Number(run.outputTokens) || 0);
                rows.push({ key: "done:" + runId, kind: "done", runId, state: run.state, steps: Number(run.stepCount) || 0, tokens,
                    seconds: Number(run.activeSeconds) || 0, cost: run.cost === null || run.cost === undefined ? null : run.cost,
                    errorCode: run.errorCode || (run.done && run.done.errorCode) || null, errorText: run.errorText || null,
                    woken: !!run.woken, failed: run.state === "TASK_STATE_FAILED", completed: run.state === "TASK_STATE_COMPLETED" });
            };
            const said = assist.talk ? assist.talk.rowsOf(state) : [];
            state.items.forEach((item, index) => {
                while (said.length && said[0].before <= index) rows.push(said.shift());
                const key = item.messageId || "local:" + item.clientMessageId;
                // a turn with no message of the user's says what began it
                if (item.runId && !woken[item.runId] && state.runs[item.runId] && state.runs[item.runId].woken) {
                    woken[item.runId] = true;
                    rows.push({ key: "woken:" + item.runId, kind: "note", text: assist.labels.wokenByWatch });
                }
                if (item.role === "user") {
                    if (item.local === "queued") return;
                    rows.push({ key, kind: "user", text: item.parts.filter((part) => part.kind === "text").map((part) => part.text).join("\n"),
                        local: item.local, error: item.error || null, clientMessageId: item.clientMessageId, segments: assist.segments(
                            item.parts.filter((part) => part.kind === "text").map((part) => part.text).join("\n"), null, true),
                        documents: item.parts.filter((part) => part.kind === "document"),
                        files: item.parts.filter((part) => part.kind === "file" && part.attachmentId),
                        images: item.parts.filter((part) => part.kind === "file" && part.image).map((part) => part.image) });
                } else if (item.role === "assistant") {
                    item.parts.forEach((part, partIndex) => {
                        const partKey = key + ":" + partIndex;
                        if (part.kind === "text") {
                            if (!part.text) return;
                            rows.push({ key: partKey, kind: "text", messageId: item.messageId, text: part.text, streaming: !!item.streaming && !part.done,
                                invented: state.references[item.messageId] || [], chips: item.chips || null, feedback: item.feedback, runId: item.runId });
                        } else if (part.kind === "reasoning") rows.push({ key: partKey, kind: "reasoning", text: part.text });
                        else if (part.kind === "tool-call") {
                            const result = state.results[part.toolCallId] || null;
                            // by its call: the stored message has parts the streamed one lacks, and its card keeps what the user types
                            rows.push({ key: "step:" + part.toolCallId, kind: "step", toolCallId: part.toolCallId, name: part.name, title: part.title || assist.stepTitle(part.name, part.arguments),
                                arguments: part.arguments || "", status: result ? result.status : assist.stepStatus(part.status), result: result ? result.text : "",
                                brief: result ? result.brief : "", images: result ? result.images || [] : [], output: result ? "" : state.output[part.toolCallId] || "",
                                isError: !!(result && result.isError), approvalId: part.approvalId || null });
                        }
                    });
                    const live = state.live[item.messageId];
                    if (live && live.reasoning) rows.push({ key: key + ":thinking", kind: "thinking", text: live.reasoning });
                }
                if (item.runId && lastOfRun[item.runId] === index) doneRow(item.runId);
            });
            rows.push(...said);
            state.queued.forEach((entry) => rows.push({ key: "queued:" + entry.inputId, kind: "queued", text: entry.text, inputId: entry.inputId }));
            state.items.filter((item) => item.role === "user" && item.local === "queued").forEach((item) => rows.push({ key: "queued:" + item.clientMessageId, kind: "queued",
                text: item.parts.filter((part) => part.kind === "text").map((part) => part.text || "").join("\n"), clientMessageId: item.clientMessageId }));
            state.notes.forEach((note) => rows.push(Object.assign({ kind: "note" }, note)));
            return assist.workers ? assist.workers.rowsWith(state, rows) : rows;
        },
        // a stored tool call's status (AgtcDone ...) as a step's
        stepStatus(status) {
            const text = String(status || "");
            if (/Done$/.test(text)) return "done";
            if (/Fail|Error/.test(text)) return "failed";
            if (/Denied|Refused/.test(text)) return "denied";
            if (/Unknown/.test(text)) return "unknown-outcome";
            if (/Await|Wait/.test(text)) return "waiting";
            if (!text || /Run|Start|Pend|running/i.test(text)) return "running";
            return text.toLowerCase();
        },
        // The title of a step whose tool gave none (tool.call's title, which the server makes): its tool and what it was asked, from
        // the arguments (the action, a path, a query or the tool run).
        stepTitle(name, args) {
            let parsed = null;
            if (args && typeof args === "object") parsed = args;
            else try { parsed = args ? JSON.parse(args) : null; } catch (err) { parsed = null; }
            // the screen tool's press and page ("Save on /apps/Orders/Edit"), else the first of the usual arguments
            const screen = parsed && typeof parsed === "object" && (typeof parsed.do === "string" || typeof parsed.go === "string") ?
                [parsed.do, parsed.go].filter((value) => typeof value === "string" && value).join(" on ") : "";
            const detail = parsed && typeof parsed === "object" ? (["action", "path", "query", "name", "tool", "skill", "question", "text"].map((key) => parsed[key])
                .find((value) => typeof value === "string" && value) || screen) : "";
            const short = detail && detail.length > 60 ? detail.slice(0, 59) + "…" : detail;
            return String(name || "") + (short ? " · " + short : "");
        },
        // the done line's text: steps, tokens, time and cost (cost only when the server gave it)
        doneText(row) {
            const labels = assist.labels;
            const parts = [];
            if (row.state === "TASK_STATE_CANCELED") parts.push(labels.canceled);
            if (row.steps) parts.push(row.steps + " " + (row.steps === 1 ? labels.step : labels.steps));
            if (row.tokens) parts.push(row.tokens.toLocaleString ? row.tokens.toLocaleString() + " " + labels.tokens : row.tokens + " " + labels.tokens);
            if (row.seconds) parts.push(row.seconds + labels.seconds);
            if (row.cost !== null && row.cost !== undefined && Number(row.cost) > 0) parts.push(labels.cost + " " + Number(row.cost).toFixed(4));
            return parts.join(" · ");
        },

        // ---- the page: follow and the page state ----

        follow: {
            // Whether this tab applies a ui.* (or handoff.started) event: follow on, the event for this tab's client id and page
            // version, and past the run's replay floor (a reload never applies an old page action).
            applies(state, runId, event, ctx) {
                const p = event && event.payload;
                if (!p || !ctx || !ctx.followOn || !ctx.clientId) return false;
                // the page stayed where the user has unsaved input (applyFollow): what the agent does elsewhere is not for it
                if (state.followHeld && event.type !== "ui.navigate") return false;
                if (p.clientId !== ctx.clientId) return false;
                if (Number(p.contextVersion) !== Number(state.contextVersion)) return false;
                const seq = event.seq === null || event.seq === undefined ? null : Number(event.seq);
                if (seq === null || isNaN(seq)) return false;
                return seq > (Number(state.floor[runId]) || 0);
            },
            // Where a fill, focus or highlight goes (target: the event's {scope, form, domId, occurrence, row, dialog, field})
            // among the page's forms (forms: in DOM order, each {name, id, dialog, inReach, fields: [names], types: {name: type},
            // multi}). The form is found
            //   - for a list row (row given): the row form <form>_<row>, else the multi form <form> with the field <field>_<row>;
            //   - by its qvt id (domId) when one form has it; several with it (a static render repeats the bare name) by occurrence;
            //   - else by name: the name or <name>_<n> (a merged render appends the section entry index), the occurrence-th in DOM
            //     order, within the scope (a dialog's forms for dialog, the page's outside dialogs first for page and find).
            // Answers {ok: true, form, index, field} or {ok: false, reason}: none, reach (outside assistReach), closed (a hidden,
            // password or file field), secret, aiOff (an ai-opt-out field, or a form in an ai-opt-out section or screen) or field
            // (the form has no such field).
            locate(target, forms, secretFields) {
                const t = target || {};
                const list = (forms || []).map((form, index) => Object.assign({ index }, form));
                const scoped = (() => {
                    if (t.scope === "dialog") return list.filter((form) => form.dialog && (!t.dialog || form.dialog === t.dialog));
                    const page = list.filter((form) => !form.dialog);
                    return page.length ? page.concat(list.filter((form) => form.dialog)) : list;
                })();
                const nameMatch = (form, name) => {
                    if (!name) return false;
                    if (form.name === name || form.id === name) return true;
                    const escaped = String(name).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
                    return new RegExp("^" + escaped + "_\\d+$").test(form.name || "") || new RegExp("^" + escaped + "_\\d+$").test(form.id || "");
                };
                let found = null;
                let field = t.field ? String(t.field) : "";
                const occurrence = Math.max(0, Number(t.occurrence) || 0);
                const nth = (candidates) => candidates[occurrence] || (candidates.length === 1 ? candidates[0] : null);
                if (t.row !== null && t.row !== undefined && t.row !== "") {
                    const rowName = t.form + "_" + t.row;
                    found = scoped.find((form) => form.name === rowName || form.id === rowName) || null;
                    if (!found) {
                        found = scoped.find((form) => form.multi && (form.name === t.form || form.id === t.form)) || null;
                        if (found) field = field + "_" + t.row;
                    }
                } else {
                    if (t.domId) {
                        const byId = scoped.filter((form) => form.id === t.domId);
                        found = byId.length === 1 ? byId[0] : byId.length ? nth(byId) : null;
                    }
                    if (!found) found = nth(scoped.filter((form) => nameMatch(form, t.form)));
                }
                if (!found) return { ok: false, reason: "none" };
                if (!found.inReach) return { ok: false, reason: "reach" };
                if (found.aiOffAll) return { ok: false, reason: "aiOff" };
                if (!field) return { ok: true, form: found, index: found.index, field: "" };
                if (assist.isSecret(field, secretFields) || assist.isSecret(t.field, secretFields) || (found.secret || []).indexOf(field) >= 0) return { ok: false, reason: "secret" };
                if (assist.isAiOff(found, field) || assist.isAiOff(found, t.field)) return { ok: false, reason: "aiOff" };
                const type = (found.types || {})[field];
                if (type && CLOSED_TYPES.indexOf(String(type).toLowerCase()) >= 0) return { ok: false, reason: "closed" };
                if (Array.isArray(found.fields) && found.fields.length && found.fields.indexOf(field) < 0) return { ok: false, reason: "field" };
                return { ok: true, form: found, index: found.index, field };
            },
            // The forms part of the page state (docs/ai/Assist.md): for each form the values the user changed (compared with the
            // values it came with) and their names in dirty. A secret name is never read; an ai-opt-out field (form.aiOff, or every
            // field of a form with aiOffAll), a hidden, password or file field, a
            // transition parameter and a value that is not text, a number, a boolean or a list of them are left out. Capped at
            // limits {maxForms, maxFormValues, maxValueChars}; a form with nothing changed is not listed.
            unsaved(forms, secretFields, limits) {
                const caps = Object.assign({}, DEFAULT_LIMITS, limits);
                const out = [];
                (forms || []).forEach((form) => {
                    if (out.length >= caps.maxForms || !form || !form.id || form.aiOffAll) return;
                    const values = {};
                    const dirty = [];
                    const now = form.values || {};
                    const original = form.original || {};
                    Object.keys(now).forEach((name) => {
                        if (dirty.length >= caps.maxFormValues) return;
                        if (META_FIELDS.indexOf(name) >= 0 || assist.isSecret(name, secretFields) || (form.secret || []).indexOf(name) >= 0 || assist.isAiOff(form, name)) return;
                        const type = (form.types || {})[name];
                        if (type && CLOSED_TYPES.indexOf(String(type).toLowerCase()) >= 0) return;
                        const text = assist.valueText(now[name]);
                        if (text === null) return;
                        const before = assist.valueText(original[name]);
                        if ((before === null ? "" : before) === text) return;
                        values[name] = text.length > caps.maxValueChars ? text.slice(0, caps.maxValueChars) : text;
                        dirty.push(name);
                    });
                    if (dirty.length) out.push({ domId: String(form.id), values, dirty });
                });
                return out;
            }
        },
        // a field value as the page state sends it: text, a number or boolean written, a list joined with commas; null otherwise
        valueText(value) {
            if (value === null || value === undefined) return "";
            if (typeof value === "string") return value;
            if (typeof value === "number" || typeof value === "boolean") return String(value);
            if (Array.isArray(value)) return value.every((item) => item === null || ["string", "number", "boolean"].indexOf(typeof item) >= 0) ? value.join(",") : null;
            return null;
        },
        // What the components of the page show (the state of each m-screen-context, vms, a later one's over an earlier's): up to 20
        // values by name, as text. Left out: one in a place kept from AI (why(el) says so), a secret name, the name of an
        // ai-opt-out field (kept {aiOff}) and a value that is not text, a number, a boolean or a list of them.
        screenState(vms, why, kept, secretFields) {
            const state = {};
            (vms || []).forEach((vm) => {
                if (!vm || !vm.state || typeof vm.state !== "object" || !vm.$el || !vm.$el.isConnected || why(vm.$el)) return;
                Object.keys(vm.state).forEach((name) => {
                    if (assist.isSecret(name, secretFields) || assist.isAiOff(kept, name)) return;
                    const text = assist.valueText(vm.state[name]);
                    if (text === null || text === "") delete state[name];
                    else if (name in state || Object.keys(state).length < 20) state[name] = text.slice(0, 200);
                });
            });
            return state;
        },
        // The page state a turn and context carry (docs/ai/Assist.md "The page state"), from the root's screenContext and what the
        // page adds: {title, forms (follow.unsaved), dialogs, state (screenState), canvas}.
        pageState(context, extra) {
            const ctx = context || {};
            const more = extra || {};
            const state = { path: ctx.path || "", parameters: {} };
            Object.keys(ctx.parameters || {}).slice(0, 50).forEach((key) => {
                const text = assist.valueText(ctx.parameters[key]);
                if (text !== null && text !== "") state.parameters[key] = text;
            });
            if (more.title) state.title = String(more.title);
            state.forms = more.forms || [];
            state.dialogs = (more.dialogs || []).slice(0, 10);
            if (ctx.record && ctx.record.entity && ctx.record.id) state.record = { entityName: ctx.record.entity, id: String(ctx.record.id), label: ctx.record.title || "" };
            const selection = ctx.selection;
            if (selection && Array.isArray(selection.ids) && selection.ids.length)
                state.selections = [{ form: selection.form, ids: selection.ids.slice(0, 20).map(String), total: selection.ids.length }];
            if (Array.isArray(ctx.filters) && ctx.filters.length) state.filters = ctx.filters.slice(0, 10).map((filter) => ({ form: filter.form, values: Object.assign({}, filter.parameters) }));
            if (Array.isArray(ctx.forms) && ctx.forms.length) state.formInfo = ctx.forms.slice(0, 10).map((form) => {
                const info = { name: form.name, kind: form.kind, fields: (form.fields || []).slice(0, 20) };
                if (typeof form.rows === "number") info.rows = form.rows;
                return info;
            });
            if (more.state && Object.keys(more.state).length) state.state = more.state;
            if (more.canvas) state.canvas = more.canvas;
            if (typeof assist.editorState === "function") {
                try { const editor = assist.editorState(); if (editor && editor.path) state.editor = editor; } catch (err) { console.info("the editor state was not read", err); }
            }
            return state;
        },
        // Whether an answered form (moqui.onFormAnswer's form: {name, id, action}) is the hand-off's: its name or id, or a name
        // with the section entry index, or a form posting to the hand-off's transition.
        handoffMatches(handoff, form) {
            if (!handoff || !form) return false;
            const name = String(handoff.form || "");
            const names = [form.name, form.id].filter((value) => value);
            if (name && names.some((value) => value === name || new RegExp("^" + name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "_\\d+$").test(value))) return true;
            const action = String(form.action || "").split("?")[0];
            return !!handoff.transition && action.endsWith("/" + handoff.transition);
        },

        // ---- the event stream ----

        // Server-Sent Events from text: the complete events ({id, event, data}, comments and retry left out) and the rest that
        // waits for more.
        parseSse(text) {
            const events = [];
            const source = String(text || "").replace(/\r\n?/g, "\n");
            let start = 0;
            let end;
            while ((end = source.indexOf("\n\n", start)) >= 0) {
                const block = source.slice(start, end);
                start = end + 2;
                const frame = { id: null, event: "message", data: null };
                const data = [];
                block.split("\n").forEach((line) => {
                    if (!line || line.charAt(0) === ":") return;
                    const colon = line.indexOf(":");
                    const field = colon < 0 ? line : line.slice(0, colon);
                    let value = colon < 0 ? "" : line.slice(colon + 1);
                    if (value.charAt(0) === " ") value = value.slice(1);
                    if (field === "id") frame.id = value;
                    else if (field === "event") frame.event = value;
                    else if (field === "data") data.push(value);
                });
                if (data.length) { frame.data = data.join("\n"); events.push(frame); }
            }
            return { events, rest: source.slice(start) };
        },
        // a frame's event: {seq, type, payload}, the id the sequence when the data has none
        frameEvent(frame) {
            if (!frame || frame.data === null) return null;
            let data;
            try { data = JSON.parse(frame.data); } catch (err) { return null; }
            if (!data || typeof data !== "object") return null;
            const seq = data.seq !== null && data.seq !== undefined ? Number(data.seq) : frame.id ? Number(frame.id) : null;
            return { seq: seq === null || isNaN(seq) ? null : seq, type: data.type || frame.event, payload: data.payload || {} };
        },
        // the parameters of a call as moqui.request posts them: an object or list as JSON text, a boolean as true/false, none left out
        callParams(params) {
            const out = {};
            Object.keys(params || {}).forEach((key) => {
                const value = params[key];
                if (value === null || value === undefined) return;
                out[key] = typeof value === "object" ? JSON.stringify(value) : String(value);
            });
            return out;
        },

        // ---- attachments, dictation, queued messages, suggested prompts, the meter, response actions (13.14) ----

        // whether a media type is one of the patterns (bootstrap.limits.attachmentTypes): the type itself or "type/*"
        typeMatches(type, patterns) {
            const lower = String(type || "").toLowerCase().split(";")[0].trim();
            if (!/^[a-z0-9.+-]+\/[a-z0-9.+-]+$/.test(lower)) return false;
            return (patterns || []).some((pattern) => {
                const one = String(pattern || "").toLowerCase().trim();
                if (one === "*/*") return true;
                if (/\/\*$/.test(one)) return lower.indexOf(one.slice(0, -1)) === 0;
                return one === lower;
            });
        },
        // a file's media type: the browser's, else by its extension for the text kinds a browser leaves empty
        fileType(file) {
            const type = String((file && file.type) || "").toLowerCase();
            if (type && type !== "application/octet-stream") return type;
            const match = /\.([a-z0-9]+)$/i.exec(String((file && file.name) || ""));
            const ext = match && match[1].toLowerCase();
            return (ext && ((assist.limits().attachmentExtensions || {})[ext] || TEXT_TYPES[ext])) || "application/octet-stream";
        },
        // Why a file cannot be attached ({code: count | size | type, text}), or null: the files attached already count, then its
        // size and its type against the limits (the server checks again, and refuses a program).
        attachmentProblem(file, attached, limits) {
            const caps = Object.assign({}, DEFAULT_LIMITS, limits);
            const labels = assist.labels;
            const name = String((file && file.name) || "");
            const count = (attached || []).filter((one) => one && one.status !== "failed").length;
            if (count >= caps.maxAttachments) return { code: "count", text: labels.attachTooMany.replace("{n}", caps.maxAttachments) };
            if ((Number(file && file.size) || 0) > caps.maxAttachmentBytes) return { code: "size", text: labels.attachTooBig.replace("{name}", name).replace("{size}", assist.sizeText(caps.maxAttachmentBytes)) };
            if (!assist.typeMatches(assist.fileType(file), caps.attachmentTypes)) return { code: "type", text: labels.attachType.replace("{name}", name) };
            return null;
        },
        // a size for people: 980 B, 12 KB, 3.4 MB
        sizeText(bytes) {
            const size = Number(bytes) || 0;
            if (size < 1024) return size + " B";
            if (size < 1024 * 1024) return Math.round(size / 1024) + " KB";
            return (Math.round(size / 104857.6) / 10) + " MB";
        },
        // The parameters of a turn: the text and the tab's ids, the page state, the agent of a new conversation, the tier, and the
        // ids of the files attached (only those uploaded; none, no parameter).
        turnParams(input) {
            const i = input || {};
            const params = { text: i.text, clientMessageId: i.clientMessageId, clientId: i.clientId, conversationId: i.conversationId || null,
                contextVersion: i.contextVersion, state: i.state || {} };
            if (assist.page) params.pageView = assist.page.version;
            if (!i.conversationId && i.agentId) params.agentId = i.agentId;
            if (i.tier) params.tier = i.tier;
            // a web page handed over: the server gives it to the agent as untrusted content from the web
            if (i.webContext && i.webContext.url) params.webContext = { url: i.webContext.url, title: i.webContext.title || "", text: i.webContext.text || "" };
            const ids = (i.attachments || []).map((one) => (one && typeof one === "object" ? (one.status && one.status !== "ready" ? null : one.attachmentId) : one))
                .filter((id) => id !== null && id !== undefined && id !== "").map(String);
            if (ids.length) params.attachments = ids;
            if (i.documents && i.documents.length) params.documents = i.documents;
            return params;
        },
        // How the composer dictates, in the order of plans/archive/Machine-Learning.md §2.10: "device" (recorded and transcribed by this
        // device's own model, moqui.speech, where the app has one downloaded), "transcribe" (recorded and sent to the server's
        // model), "browser" (the browser's speech API, only when the admin allows it and there is no transcription model), or
        // null (no button).
        dictationMode(features, env) {
            const f = features || {};
            const e = env || {};
            if (e.device && e.mediaRecorder) return "device";
            if (f.transcribe) return e.mediaRecorder ? "transcribe" : null;
            return f.browserDictation && e.speech ? "browser" : null;
        },
        // An answer's markdown as text to read aloud: code blocks, images, links' targets and the marks left out, each line
        // (a heading, an item) a sentence of its own.
        speakableText(markdown) {
            const lines = String(markdown || "")
                .replace(/```[\s\S]*?(```|$)/g, "\n")
                .replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
                .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
                .replace(/`([^`]*)`/g, "$1")
                .replace(/^\s*([-*_]\s*){3,}$/gm, "")
                .replace(/^\s{0,3}(#{1,6}|>|[-*+]|\d+[.)])\s+/gm, "")
                .replace(/\*+|~~/g, "")
                .replace(/(^|[^\w])_+|_+(?=[^\w]|$)/g, "$1")
                .split("\n").map((line) => line.replace(/\s+/g, " ").trim()).filter((line) => line);
            return lines.map((line) => (/[.!?:;。！？]$/.test(line) ? line : line + ".")).join(" ");
        },
        // the dictated text after the draft, never sent by itself
        insertDictation(draft, text) {
            const before = String(draft || "");
            const said = String(text || "").trim();
            if (!said) return before;
            return before && !/\s$/.test(before) ? before + " " + said : before + said;
        },
        // the parameters of a queued message's Edit (with its new text) or Cancel
        queuedParams(inputId, op, text) {
            const params = { inputId: String(inputId), op: op === "cancel" ? "cancel" : "edit" };
            if (params.op === "edit") params.text = String(text || "");
            return params;
        },
        // A queued message's Edit or Cancel answered (POST queued): its new text, or the row gone.
        queuedAnswered(state, inputId, json) {
            const data = json || {};
            const index = state.queued.findIndex((entry) => String(entry.inputId) === String(inputId));
            if (index < 0) return state;
            if (data.status === "canceled") state.queued.splice(index, 1);
            else if (data.text !== undefined && data.text !== null) state.queued[index].text = String(data.text);
            return state;
        },
        // GET prompts' parameters for the page: its path and the record of its screen context
        promptParams(context, agentId) {
            const ctx = context || {};
            const params = { path: ctx.path || "" };
            if (ctx.record && ctx.record.entity && ctx.record.id) { params.entityName = ctx.record.entity; params.recordId = String(ctx.record.id); }
            if (agentId) params.agentId = agentId;
            return params;
        },
        promptKey(params) { const p = params || {}; return [p.path || "", p.entityName || "", p.recordId || "", p.agentId || ""].join("|"); },
        // A suggested prompt chosen: {send: true, text} sends it at once; else {send: false, draft} fills the composer (an empty
        // one with the text as it is, so "@skill-name " keeps its space; else after what is there).
        promptChoice(prompt, draft) {
            const text = String((prompt && (prompt.text || prompt.label)) || "");
            if (prompt && prompt.send && text.trim()) return { send: true, text: text.trim() };
            const before = String(draft || "");
            return { send: false, draft: before.trim() ? before.replace(/\s+$/, "") + " " + text : text };
        },
        // The context meter (conversation.context): the percent of the budget used, "warning" (amber) from 80% or when the
        // model's window is less than the agent needs (short), and its tooltip with the tokens used, the budget, the model and
        // that shortfall; null before any model call.
        contextMeter(context) {
            if (!context || typeof context !== "object") return null;
            const used = Number(context.usedTokens) || 0;
            const budget = Number(context.budgetTokens) || 0;
            let percent = context.percent !== null && context.percent !== undefined && context.percent !== "" ? Number(context.percent) : budget ? (used * 100) / budget : NaN;
            if (isNaN(percent)) return null;
            percent = Math.max(0, Math.round(percent));
            const labels = assist.labels;
            const number = (value) => (value.toLocaleString ? value.toLocaleString() : String(value));
            const short = !!context.short && Number(context.agentWindowTokens) > 0;
            return { percent, value: Math.min(100, percent), level: percent >= 80 || short ? "warning" : "normal", used, budget, modelId: context.modelId || "", short,
                tooltip: labels.contextUsed + ": " + number(used) + " / " + number(budget) + " " + labels.tokens + " (" + percent + "%)" +
                    (context.modelId ? " · " + context.modelId : "") + (context.estimated ? " · " + labels.estimated : "") +
                    (short ? " · " + labels.contextShort.replace("{n}", number(Number(context.agentWindowTokens))) : "") };
        },
        // The response actions an answer shows (GET prompts' responseActions): the builtin download; an app's with a url, but one
        // that requires a record only when the page has one.
        responseActionsFor(actions, record) {
            const hasRecord = !!(record && record.entity && record.id);
            return (actions || []).filter((action) => {
                if (!action || !action.key) return false;
                if (action.builtin) return action.key === "download";
                if (!action.url) return false;
                return !action.requiresRecord || hasRecord;
            });
        },
        // An app's response action as the quick-create frame's URL: its screen through safePath with the page's record
        // (entityName, recordId). The answer's text never goes in the URL (it would land in access logs): it waits in
        // sessionStorage and is put in the frame form's textParameter field once the form is there (responseTextFill).
        responseActionUrl(action, text, record, options) {
            const opts = options || {};
            const params = {};
            if (record && record.entity && record.id) { params.entityName = record.entity; params.recordId = String(record.id); }
            const checked = assist.safePath(action && action.url, params, { linkBase: opts.linkBase || "/qapps" });
            if (!checked.ok) return checked;
            const name = action.textParameter ? String(action.textParameter) : "";
            if (name && !/^[A-Za-z0-9_.-]{1,100}$/.test(name)) return { ok: false, error: "a text parameter name that is not plain" };
            return { ok: true, url: checked.url, field: name, text: String(text || "") };
        },
        // The form of the quick-create frame that has the response action's field, among the page's forms: {form, field}.
        responseTextTarget(forms, field, frameEl) {
            if (!field || !frameEl) return null;
            const found = (forms || []).find((form) => form && form.el && frameEl.contains(form.el) && (form.fields || []).indexOf(field) >= 0);
            return found ? { form: found, field } : null;
        },
        // the builtin download: the answer's Markdown as a .md file named for the conversation and the time
        markdownFile(text, title, now) {
            const date = now instanceof Date ? now : new Date(now || Date.now());
            const pad = (n) => (n < 10 ? "0" : "") + n;
            const slug = String(title || "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40) || "answer";
            const stamp = date.getFullYear() + pad(date.getMonth() + 1) + pad(date.getDate()) + "-" + pad(date.getHours()) + pad(date.getMinutes());
            const content = String(text || "");
            return { fileName: "assist-" + slug + "-" + stamp + ".md", type: "text/markdown;charset=utf-8", content: /\n$/.test(content) ? content : content + "\n" };
        },

        // ---- inline text actions on rich-text fields (m-rich-text in WebrootVue.qvt.js) ----

        textActionList() { return TEXT_ACTIONS.map((key) => ({ key, label: assist.labels[key] || key })); },
        // POST textAction's parameters ({ok, params}) or why not ({ok: false, error}): a known action, some text, at most
        // maxTextActionChars; language for translate (the server's default is the user's locale), the field's label.
        textActionParams(action, text, options) {
            const opts = options || {};
            const labels = assist.labels;
            if (TEXT_ACTIONS.indexOf(action) < 0) return { ok: false, error: "unknown action " + action };
            const value = String(text || "");
            if (!value.trim()) return { ok: false, error: labels.textEmpty };
            const max = Number(opts.maxChars) || DEFAULT_LIMITS.maxTextActionChars;
            if (value.length > max) return { ok: false, error: labels.textTooLong.replace("{n}", max) };
            const params = { action, text: value };
            if (action === "translate" && opts.language) params.language = String(opts.language);
            if (opts.field) params.field = String(opts.field).slice(0, 200);
            return { ok: true, params };
        },
        // A proposal as editor HTML, escaped (a proposal never brings markup): inline, its lines with <br> (one paragraph put in a
        // selection), else a paragraph for each run of lines.
        proposalHtml(text, inline) {
            const value = String(text || "").replace(/\r\n?/g, "\n").trim();
            if (!value) return "";
            const paragraphs = value.split(/\n[ \t]*\n+/).map((para) => para.split("\n").map(escapeHtml).join("<br>"));
            if (inline && paragraphs.length === 1) return paragraphs[0];
            return paragraphs.map((para) => "<p>" + para + "</p>").join("");
        },
        // What a proposal does to the editor (source: {selected, from, to, text} when it was asked; current: the editor's text
        // between from and to now), content being what Tiptap's insertContentAt or setContent takes:
        //   {kind: "range", from, to, content}  replace the selection (only while it still holds the text sent); one line is a
        //                                       text node, as Tiptap inserts a string of plain text as it is (entities and all)
        //   {kind: "all", content}              replace the whole field
        //   {kind: "after", pos, content}       insert below the block the selection ends in
        //   {kind: "end", content}              insert below the field's text
        // A selection that changed meanwhile is never overwritten: the proposal goes below the text instead.
        proposalEdit(source, proposal, mode, current) {
            const src = source || {};
            const replace = mode === "replace";
            const said = String(proposal || "").replace(/\r\n?/g, "\n").trim();
            if (src.selected && replace && current === src.text) {
                const inline = !/\n[ \t]*\n/.test(said) && !/\n[ \t]*\n/.test(String(src.text || ""));
                return { kind: "range", from: src.from, to: src.to, content: !said ? "" : said.indexOf("\n") < 0 ? { type: "text", text: said } : assist.proposalHtml(said, inline) };
            }
            const content = assist.proposalHtml(said, false);
            if (!src.selected && replace) return { kind: "all", content };
            if (src.selected && current === src.text) return { kind: "after", pos: src.to, content };
            return { kind: "end", content };
        },
        // A proposal applied to plain text (the plain-text toggle, a textarea): replace the selection or the whole text, or insert
        // it after the line the selection ends in (else at the end) with a blank line; a changed selection is never overwritten.
        applyTextProposal(text, source, proposal, mode) {
            const value = String(text || "");
            const src = source || {};
            const said = String(proposal || "").trim();
            const holds = src.selected && value.slice(src.from, src.to) === src.text;
            if (mode === "replace") {
                if (holds) return value.slice(0, src.from) + said + value.slice(src.to);
                if (!src.selected) return said;
            }
            const lineEnd = holds ? value.indexOf("\n", src.to) : -1;
            const at = lineEnd >= 0 ? lineEnd : value.length;
            const before = value.slice(0, at).replace(/\s+$/, "");
            const after = value.slice(at).replace(/^\s+/, "");
            return (before ? before + "\n\n" : "") + said + (after ? "\n\n" + after : "");
        },

        // ---- memory and skills ----

        // the memory gates (GET memories', POST memory's or the conversation's memory): the user's preference, this
        // conversation's override (null: it follows the preference) and the one in effect
        memoryOf(json) {
            const data = json || {};
            const preference = data.preference === undefined || data.preference === null ? true : !!data.preference;
            const conversation = data.conversation === undefined || data.conversation === null || data.conversation === "" ? null : !!data.conversation;
            const effective = data.effective !== undefined && data.effective !== null ? !!data.effective : conversation !== null ? conversation : preference;
            return { preference, conversation, effective };
        },
        // POST memory op=setting: create on or off, for always (the preference) or only this conversation; create null with
        // conversation clears the override (an empty create)
        memorySettingParams(create, scope, conversationId) {
            if (scope === "conversation") {
                return { op: "setting", scope: "conversation", conversationId: conversationId ? String(conversationId) : null,
                    create: create === null || create === undefined ? "" : create ? "true" : "false" };
            }
            return { op: "setting", scope: "always", create: create ? "true" : "false" };
        },
        // POST memory's other ops: add (text, days), edit (memoryId, text, days), forget (memoryId), lessonDelete (lessonId)
        memoryParams(op, input) {
            const i = input || {};
            const days = i.days === null || i.days === undefined || i.days === "" ? null : Math.max(1, Math.round(Number(i.days)) || 1);
            if (op === "add") return { op, text: String(i.text || "").trim().slice(0, 200), days };
            if (op === "edit") return { op, memoryId: String(i.memoryId), text: String(i.text || "").trim().slice(0, 200), days };
            if (op === "forget") return { op, memoryId: String(i.memoryId) };
            if (op === "lessonDelete") return { op, lessonId: String(i.lessonId) };
            return null;
        },

        // ---- Assist settings: what the user turns off for agents (GET and POST settings) ----

        // the dialog's lists, each with the kind POST settings takes and the field of a row's id
        SETTINGS_LISTS: { tools: { kind: "tool", id: "name" }, permissions: { kind: "permission", id: "id" }, authorizations: { kind: "authz", id: "artifactGroupId" } },
        settingsId(list, row) { const of = assist.SETTINGS_LISTS[list]; return of && row ? String(row[of.id] || "") : ""; },
        // a row the user may turn on or off: not locked (AgentUse) and not a deny
        settingsEditable(row) { return !!row && !row.locked && !row.deny; },
        // the rows whose id, description, groups, classification or bundle have every word of text, in their order
        settingsFilter(list, rows, text) {
            const words = String(text || "").toLowerCase().split(/\s+/).filter(Boolean);
            if (!words.length) return (rows || []).slice();
            return (rows || []).filter((row) => {
                const groups = (row.groups || []).map((group) => group.userGroupId + " " + (group.description || "")).join(" ");
                const hay = [assist.settingsId(list, row), row.description, row.classification, row.kind, groups,
                    row.bundle ? row.bundle.description + " " + row.bundle.appName : ""].join(" ").toLowerCase();
                return words.every((word) => hay.indexOf(word) >= 0);
            });
        },
        settingsCounts(rows) {
            const on = (rows || []).filter((row) => row.on !== false).length;
            return { on, off: (rows || []).length - on };
        },
        // the most ids one POST settings takes (the server's limit); more go in calls of this many
        SETTINGS_MAX_IDS: 500,
        settingsChunks(ids, size) {
            const out = [];
            for (let at = 0; at < (ids || []).length; at += size) out.push(ids.slice(at, at + size));
            return out;
        },
        // POST settings: one id or several (bulk), on or off
        settingsParams(list, ids, on, agentId) {
            const of = assist.SETTINGS_LISTS[list];
            if (!of || !ids || !ids.length) return null;
            const params = { kind: of.kind, on: on ? "true" : "false" };
            if (ids.length === 1) params.id = String(ids[0]); else params.ids = ids.map(String);
            if (agentId) params.agentId = String(agentId);
            return params;
        },
        // the ids of the editable rows of rows that are not as wanted: what Turn all on (or off) changes
        settingsBulkIds(list, rows, on) {
            return (rows || []).filter((row) => assist.settingsEditable(row) && (row.on !== false) !== !!on).map((row) => assist.settingsId(list, row));
        },
        // set rows on or off at once (the optimistic change): the rows' values before, to put back on an error
        settingsMark(data, list, ids, on) {
            const before = {};
            ((data && data[list]) || []).forEach((row) => {
                const id = assist.settingsId(list, row);
                if (ids.indexOf(id) >= 0) { before[id] = row.on; row.on = !!on; }
            });
            return before;
        },
        settingsRestore(data, list, before) {
            ((data && data[list]) || []).forEach((row) => {
                const id = assist.settingsId(list, row);
                if (Object.prototype.hasOwnProperty.call(before, id)) row.on = before[id];
            });
        }
    };
    // The canvas dialects (plan 4.10): each registers its component when its script loads (js/WebrootAssistCanvas.js
    // registers openui); the server lists the ones an agent offers in bootstrap's dialects.
    assist.dialects = {
        list: {},
        register(name, def) { assist.dialects.list[name] = Object.assign({ name }, def); return assist.dialects.list[name]; },
        get(name) { return assist.dialects.list[name || "openui"] || null; },
    };
    // An approval kind's own card body (plans/archive/design-dev-aide.md 13.3): a component name by targetKind, given the card; it
    // may emit "arguments" with the edited arguments that Approve then sends (the dev-aide registers "file").
    assist.approvalRenderers = {};
    // What else a kind with a card body of its own has of the card: { icon, badge(card) }, its icon and, once decided, its
    // {label, color}. Its body then has the card's buttons too (a plan's, js/WebrootAssistModes.js).
    assist.approvalCards = {};
    // What an approval's Approve does in the page before it decides, by the approval's targetName: given the card and
    // its arguments (as edited), a promise of the arguments to approve with. The dev tools' terminal "open" opens the
    // shell from this page (the terminal's checks are this request's) and approves with its sessionId.
    assist.approvalActions = {
        "terminal-open": (card, args) => {
            const terminal = moqui.terminal;
            if (!terminal || !terminal.open) return Promise.reject(new Error(assist.labels.terminalUnavailable));
            // the card's own arguments (the server sends them for a page action): never a shell opened for less
            if (!args || args.action !== "open") return Promise.reject(new Error("The card does not say what to open"));
            return terminal.open("host", { profileName: args.profileName, directory: args.directory, title: args.title })
                .then((sessionId) => Object.assign({}, args, { sessionId }));
        },
    };
    // Actions on the code blocks of an answer (plans/archive/design-dev-aide.md 13.4): { key, label, icon, run(code, language) },
    // registered by a page such as the dev-aide's Workspace (Insert at cursor, Replace selection, Propose as change).
    assist.codeActions = {
        list: [],
        register(action) { assist.codeActions.remove(action.key); assist.codeActions.list.push(action); if (assist.state) assist.state.codeActionCount++; },
        remove(key) { const at = assist.codeActions.list.findIndex((item) => item.key === key); if (at >= 0) assist.codeActions.list.splice(at, 1); if (assist.state) assist.state.codeActionCount++; },
        // the fenced code blocks of a Markdown text, in order: [{ code, language }]
        blocks(text) {
            const out = [];
            const fence = /```([A-Za-z0-9_+-]*)[^\n]*\n([\s\S]*?)```/g;
            let found;
            while ((found = fence.exec(String(text || "")))) out.push({ language: found[1] || "", code: found[2] });
            return out;
        },
    };
    // A page's editor for the page state (plans/archive/design-dev-aide.md 13.4): a function answering { root, path, language, view,
    // unsaved, element, line, selection, problems, artifact }, set by the dev-aide's Workspace while it is the page.
    assist.editorState = null;
    // The first agent of the picker's: one reached by its name only (listed false) is never what a tab starts with.
    assist.firstAgent = (agents) => (agents || []).find((agent) => agent.listed !== false) || null;
    // The agent whose startPath (other than /apps) the page is under, the longest first: the dev agent on Dev AIDE's pages.
    assist.agentForPath = (agents, path) => {
        const page = String(path || "").replace(/^\/qapps(\/|$)/, "/apps$1");
        const found = (agents || []).filter((agent) => agent.listed !== false && agent.startPath && agent.startPath !== "/apps" && agent.startPath !== "/"
            && (page === agent.startPath || page.indexOf(agent.startPath + "/") === 0)).sort((a, b) => b.startPath.length - a.startPath.length);
        return found.length ? found[0].agentId : null;
    };
    moqui.assist = assist;

    // ---- the drawer in the page (assist.start; nothing below runs under Node) ----

    // the state the components draw
    assist.state = reactive({ available: false, bootstrap: null, open: false, folded: false, canvasPage: false, canvasWidth: null, mounted: false, pane: "chat", width: 420, followOn: true,
        convo: assist.emptyState(), draft: "", tier: null, agentId: null, tasks: null, taskCount: 0, history: { list: [], search: "", loading: false, hasMore: false, filter: "all", pageIndex: 0, editing: null },
        streaming: false, polling: false, error: "", announce: "", busy: {}, canvasLoaded: false, canvasError: "",
        // 13.14: the files of the draft, the suggested prompts and response actions of the page, dictation, the panes' lists, the
        // skill editor, and the features a call the server does not have (501, 404) turned off
        attachments: [], driveSearch: null, workerDrafts: {}, prompts: { list: [], actions: null, pageActions: [], key: "" }, codeActionCount: 0, dictation: { recording: false, busy: false }, off: {},
        // listening for the assistant's name on this device (on, and its state: waiting, transcribing, following, speaking)
        listen: { on: false, state: "off", followUntil: 0 },
        // talking with the voice (js/WebrootAssistLive.js)
        talk: { on: false, state: "off", muted: false, showing: "" },
        // a web page the desktop app handed over (plans/archive/Autofill-Tools.md §3.11): {url, title, text}, sent with the next turn
        webContext: null,
        memoryPane: { memories: [], lessons: [], loading: false, error: "" }, skillsPane: { list: [], loading: false, error: "" }, skillEditor: null,
        // the Settings dialog: its tab, the lists GET settings answered, each list's filter, and the error of the last change
        settings: { open: false, tab: "tools", loading: false, error: "", nameError: "", turnsError: "", screensError: "", data: null, filter: { tools: "", permissions: "", authorizations: "" },
            seq: 0, posting: 0, raced: false },
        // the page's modal dialogs open (m-dialog counts them): Assist stays usable beside them (issue 206, beside())
        pageModals: 0 });

    const S = () => assist.state;
    // a label with the agent's name in place of {name}: the user's own name for Assist (docs/ai/Assist.md "The assistant's
    // name"), or the agent picked
    const named = (labels, name) => {
        const out = {};
        Object.keys(labels).forEach((key) => {
            const text = labels[key];
            out[key] = typeof text === "string" && text.indexOf("{name}") >= 0 ? text.split("{name}").join(name) : text;
        });
        return out;
    };
    // a component's labels: Assist's and the page's, named; reading the agent's name makes a computed follow it
    const labelsOf = (vm) => named(Object.assign({}, assist.labels, vm && vm.$root && vm.$root.labels ? pick(vm.$root.labels) : null), assist.agentName());
    // the page's labels Assist takes (qapps.xml localizes assist and askAssist; the others are moqui.assist.labels)
    const pick = (labels) => {
        const out = {};
        Object.keys(assist.labels).forEach((key) => { if (labels[key] !== undefined) out[key] = labels[key]; });
        return out;
    };
    const storage = (kind) => { try { return root[kind] || null; } catch (err) { return null; } };
    const keep = (kind, key, value) => {
        const store = storage(kind);
        if (!store) return;
        try { if (value === null || value === undefined) store.removeItem(key); else store.setItem(key, String(value)); } catch (err) { /* not kept */ }
    };
    const kept = (kind, key) => { const store = storage(kind); try { return store ? store.getItem(key) : null; } catch (err) { return null; } };

    Object.assign(assist, {
        vm: null,
        clientId: null,
        stream: null,
        agentNav: false,
        agentNavAt: 0,
        lastInputAt: 0,
        followQueue: [],
        followBusy: false,
        lastSaveOk: 0,
        ctx() { return { clientId: assist.clientId, followOn: S().followOn }; },
        paths() { return (S().bootstrap && S().bootstrap.paths) || { calls: "/assist", events: "/assist/runs/{runId}/events", catchUp: "/assist/runs/{runId}/events.json" }; },
        base() { return (assist.vm && assist.vm.appRootPath) || moqui.appRootPath || ""; },
        // a call of /assist (docs/ai/Assist.md): resolves to its JSON, rejects with {status, json, errors}
        call(name, params, method) {
            const verb = method || "GET";
            // approving some acts asks for a recent sign-in (docs/security/Recent-Auth.md): confirmed, the decision is sent again
            const reauth = name === "decide" || name === "allowOnce";
            return moqui.request(assist.base() + assist.paths().calls + "/" + name, { method: verb, params: assist.callParams(params), reauth }).then((result) => result.json || {}, (err) => {
                const json = err && err.json ? err.json : null;
                throw { status: err ? err.status : 0, json, errors: json && json.errors ? String(json.errors) : (err && err.status ? "HTTP " + err.status : "network") };
            });
        },
        // The agent's name as the user knows it: the picked agent's from the bootstrap (for assist the user's own name for
        // it, ASSIST_NAME), else before the bootstrap the user's preference, else the label
        agentName() {
            const boot = S().bootstrap;
            const agents = boot && Array.isArray(boot.agents) ? boot.agents : [];
            const agent = agents.find((one) => one.agentId === ((S().convo && S().convo.agentId) || S().agentId));
            if (agent && agent.name) return agent.name;
            const preferences = (moqui.config && moqui.config.preferences) || {};
            const preferred = typeof preferences.ASSIST_NAME === "string" ? preferences.ASSIST_NAME.trim() : "";
            return preferred && preferred.length <= 32 ? preferred : assist.labels.assist;
        },
        // assist.labels with the agent's name in place of {name}, for code outside the drawer's components (m-rich-text)
        namedLabels() { return named(assist.labels, assist.agentName()); },
        secretFields() { return (S().bootstrap && S().bootstrap.secretFields) || DEFAULT_SECRETS; },
        limits() { return Object.assign({}, DEFAULT_LIMITS, S().bootstrap && S().bootstrap.limits); },
        isAdmin() { return !!(S().bootstrap && S().bootstrap.features && S().bootstrap.features.admin); },
        features() { return (S().bootstrap && S().bootstrap.features) || {}; },
        // a feature of the bootstrap that the server has not answered 501 or 404 for
        featureOn(name) {
            return !!(S().available && assist.features()[name] && !S().off[name] &&
                (name !== "documents" || !assist.pageAiOff(root.document)));
        },
        // whether a rich-text field offers Assist's text actions (m-rich-text's toolbar)
        textActionsOn() { return assist.featureOn("textActions"); },
        // what a Translate may target ([{code, name}], the user's language first: bootstrap features.languages)
        textLanguages() {
            const list = assist.features().languages;
            return Array.isArray(list) ? list.filter((one) => one && typeof one.code === "string" && one.code) : [];
        },
        // a call the server does not have (yet): its feature goes away rather than the drawer breaking
        turnOff(name, err) {
            if (!err || (err.status !== 501 && err.status !== 404)) return false;
            S().off = Object.assign({}, S().off, { [name]: true });
            return true;
        },
        // a multipart POST of /assist (attachments, transcribe): resolves to its JSON, rejects as call does
        upload(name, form) {
            return moqui.request(assist.base() + assist.paths().calls + "/" + name, { method: "POST", params: form }).then((result) => result.json || {}, (err) => {
                const json = err && err.json ? err.json : null;
                throw { status: err ? err.status : 0, json, errors: json && json.errors ? String(json.errors) : (err && err.status ? "HTTP " + err.status : "network") };
            });
        },

        // Start in the page: the tab's id, the bootstrap (which shows the button for a user who may use Assist), the keys, the
        // URL listener, the hand-off's form answers, the AgentRun signals and the page's visibility.
        // The labels in the user's language, once: each English label through the l10n catalog (the app mounts once the
        // catalog is in, as the chat card's localizeTree takes it), the English kept in labelsEn. In place, so the
        // methods that read assist.labels directly get them too; mr-l10n carries the es and zh rows.
        localizeLabels(localize) {
            if (!assist.labelsEn) assist.labelsEn = Object.assign({}, assist.labels);
            if (typeof localize !== "function") return;
            Object.keys(assist.labelsEn).forEach((key) => {
                const text = localize(assist.labelsEn[key]);
                assist.labels[key] = typeof text === "string" && text ? text : assist.labelsEn[key];
            });
        },

        start(vm) {
            // the page's settings say whether the user may use Assist (qapps.xml: the llm feature on and AgentUse)
            if (assist.vm || !(moqui.config && moqui.config.assist)) return;
            // a page in a preview frame (a proposed change's Preview) is a picture of the page, not a place to talk to Assist
            if (moqui.previewToken) return;
            assist.vm = vm;
            assist.clientId = assist.clientIdOf(storage("sessionStorage"));
            assist.localizeLabels(moqui.l10n && moqui.l10n.localize ? (text) => moqui.l10n.localize(text) : null);
            if (vm.labels) Object.assign(assist.labels, pick(vm.labels));
            const width = Number(kept("localStorage", "ASSIST_WIDTH"));
            if (width >= 320 && width <= 720) S().width = width;
            const canvasWidth = Number(kept("localStorage", "ASSIST_CANVAS_WIDTH"));
            if (canvasWidth >= 320) S().canvasWidth = canvasWidth;
            S().followOn = kept("localStorage", "ASSIST_FOLLOW") !== "false";
            if (vm.urlListeners) vm.urlListeners.push((url) => assist.onUrl(url));
            assist.formAnswerOff = moqui.onFormAnswer ? moqui.onFormAnswer((answer) => assist.onFormAnswer(answer)) : null;
            assist.registerFloat();
            if (moqui.keymap) assist.keysOff = moqui.keymap.registerScope("global", [
                { keys: "Mod+J", action: "assist", label: assist.labels.assist, run: () => { assist.toggle(true); return true; } },
                { keys: "Mod+.", action: "assistStop", label: assist.labels.stop, when: () => !!S().convo.activeRunId, run: () => { assist.stop(); return true; } }
            ]);
            if (vm.notificationClient) vm.notificationClient.registerListener("AgentRun", (message) => assist.onSignal(message));
            const doc = root.document;
            if (doc && doc.addEventListener) {
                doc.addEventListener("visibilitychange", () => assist.onVisibility());
                // the user's own input, which tells a navigation of theirs from one the page makes after the agent's
                const input = () => { assist.lastInputAt = Date.now(); };
                doc.addEventListener("pointerdown", input, true);
                doc.addEventListener("keydown", input, true);
            }
            assist.loadBootstrap();
        },
        loadBootstrap() {
            return assist.call("bootstrap").then((json) => {
                S().bootstrap = json;
                const features = json.features || {};
                // reading aloud through the drawer's speak call where this user has it (moqui.speech's assist way)
                if (moqui.speech && moqui.speech.offer) moqui.speech.offer(features);
                S().available = features.enabled !== false && Array.isArray(json.agents) && json.agents.length > 0;
                if (!S().available) return;
                // an agent picked already (the picker, a page action) stays; else the page's (its startPath), else the default
                const page = assist.vm && assist.vm.screenContext ? assist.vm.screenContext.path : (root.location ? root.location.pathname : "");
                const picked = S().agentId && json.agents.some((agent) => agent.agentId === S().agentId) ? S().agentId : null;
                S().agentId = picked || assist.agentForPath(json.agents, page) || json.defaultAgentId || (assist.firstAgent(json.agents) || {}).agentId || null;
                const wanted = assist.wantedConversation();
                // floated when the page was left (localStorage, per device): a float again, shown or hidden as it was (§10.9)
                if (moqui.floats && moqui.floats.wasFloated("assist", "")) assist.undock(true);
                if (wanted.id && wanted.taskId && assist.workers) assist.workers.openAt(wanted.id, wanted.taskId);
                else if (wanted.id) {
                    assist.load(wanted.id).catch(() => {});
                    if (wanted.open) assist.openDrawer();
                }
                assist.refreshTasks();
            }, (err) => { S().available = false; if (err.status && err.status !== 403 && err.status !== 404 && err.status !== 401) console.info("Assist is not available", err.errors); });
        },
        // ?assist=<conversationId> opens the drawer on it, at the card of &assistTask=<taskId>; else the tab's conversation of before a reload, open as it was
        wantedConversation() {
            const search = root.location && root.location.search ? root.location.search : "";
            const match = /[?&]assist=([^&#]+)/.exec(search);
            const card = /[?&]assistTask=([^&#]+)/.exec(search);
            // one that is not well formed names nothing
            const named = (found) => { try { return found ? decodeURIComponent(found[1]) : null; } catch (err) { return null; } };
            if (named(match)) return { id: named(match), taskId: named(card), open: true };
            return { id: kept("sessionStorage", "moqui.assist.conversation"), open: kept("sessionStorage", "moqui.assist.open") === "true" };
        },

        // ---- the drawer ----

        // Show Assist in whichever form is current (§10.5): the drawer, or the float shown and raised while it is undocked.
        openDrawer(focus) {
            S().mounted = true;
            S().folded = false;
            S().canvasPage = false;
            const float = assist.floatOf();
            if (float) moqui.floats.focus(float.id);
            else {
                S().open = true;
                keep("sessionStorage", "moqui.assist.open", "true");
            }
            assist.schedulePrompts();
            assist.checkDeviceDictation();
            if (focus) assist.focusComposer();
        },
        closeDrawer() { S().open = false; S().folded = false; S().canvasPage = false; keep("sessionStorage", "moqui.assist.open", "false"); },
        // The phone's View page pill (AS25): below 600 px the docked drawer covers the page, so while the agent shows the
        // user a page (a navigation it applied, a hand-off's form) it folds into a bar at the bottom with the status; a tap
        // opens it again. Never for a float, nor wider screens, where the page is beside the drawer.
        isPhone() { return (Number(root.innerWidth) || 1024) < 600; },
        shouldFold(type, where) {
            const at = where || {};
            return !!(at.phone && at.open && !at.floated && (type === "ui.navigate" || type === "handoff.started"));
        },
        fold(kind) { S().folded = kind || "page"; S().open = false; },
        unfold() { S().folded = false; assist.openDrawer(); },
        // the hand-off the pill acts on: the conversation's one still watching a form
        watchingHandoff() {
            const handoffs = S().convo.handoffs || {};
            return Object.keys(handoffs).map((key) => handoffs[key]).find((one) => assist.watching(one)) || null;
        },
        // Mod+J and the header button: open and focus the composer; from inside Assist it closes the drawer, or hides the float
        // (a hidden float is still a float: the next one shows it)
        toggle(fromKey) {
            const doc = root.document;
            const inside = doc && doc.activeElement && doc.activeElement.closest && doc.activeElement.closest(".m-assist-body");
            if (assist.shown() && (!fromKey || inside)) assist.hide();
            else assist.openDrawer(true);
        },
        // ---- undocked (plans/archive/Terminal-Fancy.md §10.5): the body floated, the drawer shut ----
        floatOf() { return moqui.floats ? moqui.floats.find("assist", "") : null; },
        floatShown() { const float = assist.floatOf(); return !!float && moqui.floats.shown(float); },
        // whether Assist is in view: the drawer open, or its float shown
        shown() { return !!S().open || assist.floatShown(); },
        // Where Assist is beside a page's modal dialog (issue 206): "drawer" (docked, from 600 px: the dialog and its backdrop
        // leave the drawer's strip), "float" (shown, not minimized: the float layer goes over the dialog), else null (below
        // 600 px the drawer and a dialog each take the whole screen). m-dialog lets the focus out to Assist while it is set.
        beside() {
            const vm = assist.vm;
            const width = vm && vm.$q && vm.$q.screen ? vm.$q.screen.width : root.innerWidth;
            if (S().open) return width >= 600 ? "drawer" : null;
            return assist.floatShown() ? "float" : null;
        },
        // m-dialog's show and hide; Assist's own dialogs and the palette's are not counted
        pageModal(open) { S().pageModals = Math.max(0, (S().pageModals || 0) + (open ? 1 : -1)); },
        // the float over a modal dialog: a page dialog open while Assist floats
        overDialog() { return S().pageModals > 0 && assist.beside() === "float"; },
        // Esc in Assist beside a page's dialog: the keys back to the top one (its first field, else the dialog itself)
        focusPageDialog() {
            const doc = root.document;
            const list = doc ? Array.from(doc.querySelectorAll(".q-dialog:not(.m-assist-popup) .q-dialog__inner"))
                .filter((el) => !/-leave-/.test(el.className || "") && !el.querySelector("#m-palette, #m-keys-help, " + SELF)) : [];
            const inner = list[list.length - 1];
            if (!inner) return false;
            const field = inner.querySelector(".default-focus, form input:not([type=hidden]):not([type=submit]):not([type=button]), form textarea, form select");
            const target = field || inner;
            if (target.focus) target.focus();
            return true;
        },
        // the second Esc and Mod+J from inside: the drawer closes, the float hides
        hide() {
            const float = assist.floatOf();
            if (float) moqui.floats.hide(float.id); else assist.closeDrawer();
        },
        // Assist's own Close: the drawer closes; a float docks closed (the float's Close)
        close() {
            const float = assist.floatOf();
            if (float) moqui.floats.close(float.id); else assist.closeDrawer();
        },
        // Undock: the drawer shuts and the body shows in a float, 420 by 640 at the right to start (then where it was last).
        // restore: at a load, as it was (hidden, minimized). Answers whether it floats.
        undock(restore) {
            const floats = moqui.floats;
            if (!floats || !floats.canFloat()) return false;
            S().mounted = true;
            if (!floats.open("assist", "", { restore: !!restore })) return false;
            if (S().open) assist.closeDrawer();
            if (!restore) assist.focusComposer();
            assist.schedulePrompts();
            return true;
        },
        // The float kind: not in Assist's reach (D18); its Dock opens the drawer, its Close leaves it shut.
        registerFloat() {
            if (!moqui.floats) return;
            moqui.floats.register("assist", { title: () => assist.labels.assist, icon: "sym_o_auto_awesome", defaultSize: { w: 420, h: 640 },
                minSize: { w: 320, h: 320 }, place: "right", inReach: false,
                badge: () => (S().taskCount ? (S().taskCount > 99 ? "99+" : String(S().taskCount)) : ""),
                dock: (shown) => { if (shown) assist.openDrawer(true); else assist.closeDrawer(); },
                // dragged to the right edge it docks: the drawer's strip there
                home: () => {
                    const area = moqui.floats.state.area;
                    const w = Math.min(S().width || 420, area.w);
                    return { edge: "right", rect: { x: area.x + area.w - w, y: area.y, w, h: area.h } };
                },
                focus: () => { assist.focusComposer(); },
                // over a page's modal dialog while one is open (issue 206); the other floats wait under it
                overModal: () => assist.overDialog() });
        },
        // How long after what opened Assist its composer has the focus (tests set it).
        focusWait: 60,
        focusComposer() {
            setTimeout(() => {
                const el = root.document && root.document.getElementById("m-assist-input");
                if (el && el.focus) el.focus();
            }, assist.focusWait);
        },
        // The drawer's width bounds: 320 to 720, and beside a canvas (Wide) up to 45% of the window when that is more.
        widthLimits(viewport, wide) {
            const max = wide ? Math.max(720, Math.round((Number(viewport) || 0) * 0.45)) : 720;
            return { min: 320, max };
        },
        // the drawer's width from its handle: its own (ASSIST_WIDTH), or beside a canvas the canvas's (ASSIST_CANVAS_WIDTH)
        setWidth(width, wide) {
            const limits = assist.widthLimits(root.innerWidth, wide);
            const value = Math.max(limits.min, Math.min(limits.max, Math.round(width)));
            if (wide) { S().canvasWidth = value; keep("localStorage", "ASSIST_CANVAS_WIDTH", value); return; }
            S().width = value;
            keep("localStorage", "ASSIST_WIDTH", S().width);
        },
        // the drawer's width now: beside a shown canvas the Wide one, within today's window
        drawerWidth() {
            if (!assist.canvasShown() || !S().canvasWidth) return S().width;
            const limits = assist.widthLimits(root.innerWidth, true);
            return Math.max(limits.min, Math.min(limits.max, S().canvasWidth));
        },
        setFollowOn(on) {
            S().followOn = !!on;
            keep("localStorage", "ASSIST_FOLLOW", on ? "true" : "false");
            if (on && S().convo.conversationId && !S().convo.follow.following) assist.followHere();
        },
        // a web page the desktop app's chrome handed over on the user's ask (moqui-assist-context): a chip in the composer, sent with
        // the next message as content from the web, never as instructions; an http or https page only
        withWebContext(detail) {
            const d = detail || {};
            const url = String(d.url || "");
            if (!/^https?:\/\//i.test(url)) return;
            S().webContext = { url, title: String(d.title || "").slice(0, 300), text: String(d.text || "").slice(0, 65536) };
            assist.openDrawer(true);
        },
        // the palette's Ask, and a button's: open the drawer and send the text; `typed` when the user wrote it
        ask(text, typed) {
            assist.openDrawer(true);
            if (String(text || "").trim()) assist.send(String(text), typed);
        },
        // Open Assist at an agent, for a page's own button: a new conversation with it (the current one when nothing is in it and
        // it is that agent's already), with `text` in the composer as a suggested prompt has it, after what the user typed. The files of
        // a question not sent yet stay with it.
        // `state` ({name: text}) goes with the page's state for the first turn. Sends nothing. False, with nothing changed, when
        // Assist is off or the user is not offered the agent: never another agent in its place.
        openAt(agentId, options) {
            const agents = (S().bootstrap && S().bootstrap.agents) || [];
            if (!S().available || !agentId || !agents.some((agent) => agent.agentId === agentId)) return false;
            const opts = options || {};
            const convo = S().convo;
            const empty = !convo.conversationId && !convo.items.length;
            const files = empty ? S().attachments : [];
            if (!empty || S().agentId !== agentId) {
                S().agentId = agentId;
                assist.newConversation();
                S().attachments = files;
            } else S().pane = "chat";
            S().error = "";
            assist.openedAt = opts.state && typeof opts.state === "object" ? { key: S().convo.key, state: Object.assign({}, opts.state) } : null;
            if (String(opts.text || "").trim()) assist.choosePrompt({ text: String(opts.text) });
            assist.loadPrompts(true);
            assist.openDrawer(true);
            return true;
        },
        newConversation() {
            assist.closeStream();
            if (assist.talk) assist.talk.stop();
            Object.assign(S().convo, assist.emptyState());
            S().pane = "chat";
            S().driveSearch = null;
            S().attachments = [];
            keep("sessionStorage", "moqui.assist.conversation", null);
            assist.focusComposer();
        },

        // ---- the conversation ----

        load(conversationId, options) {
            if (!conversationId) return Promise.resolve();
            const opts = options || {};
            const modeSeq = S().convo.modeSeq;
            return assist.call("conversation", { conversationId, clientId: assist.clientId }).then((json) => {
                const convo = S().convo;
                if (opts.onlyIf && convo.conversationId !== opts.onlyIf) return;
                // in place of another, or of a new one not made yet: nothing of that one stays, the mode picked for it above all
                if (convo.conversationId !== String(conversationId)) {
                    S().attachments = [];
                    S().driveSearch = null;
                    Object.assign(convo, assist.emptyState());
                }
                assist.snapshot(convo, json, Object.assign({ modeSeq }, assist.ctx()));
                keep("sessionStorage", "moqui.assist.conversation", convo.conversationId);
                S().pane = opts.pane || S().pane;
                // a watch of this page: its form's Save ringed (again, as a page drawn since lost the mark)
                Object.keys(convo.handoffs).forEach((key) => { if (assist.watching(convo.handoffs[key])) assist.markSave(convo.handoffs[key]); });
                assist.ensureStream();
            }, (err) => {
                if (err.status === 404) {
                    keep("sessionStorage", "moqui.assist.conversation", null);
                    if (S().convo.conversationId === conversationId) Object.assign(S().convo, assist.emptyState());
                }
                throw err;
            });
        },
        refresh() {
            clearTimeout(assist.refreshTimer);
            const id = S().convo.conversationId;
            assist.refreshTimer = setTimeout(() => { assist.load(id, { onlyIf: id }).catch(() => {}); }, 150);
        },
        loadEarlier() {
            const convo = S().convo;
            const first = convo.items.find((item) => item.seq !== null && item.seq !== undefined);
            if (!convo.conversationId || !first) return Promise.resolve();
            return assist.call("conversation", { conversationId: convo.conversationId, clientId: assist.clientId, beforeSeq: first.seq }).then((json) => {
                const older = (json.items || []).filter((item) => !convo.items.some((other) => other.messageId === String(item.messageId)));
                const scratch = assist.emptyState();
                assist.snapshot(scratch, { conversation: json.conversation, items: older }, assist.ctx());
                convo.items.splice(0, 0, ...scratch.items);
                Object.assign(convo.results, scratch.results);
                convo.hasEarlier = !!json.hasEarlier;
            });
        },

        // ---- the canvas (docs/ai/Assist.md "The canvas"; the dialects are js/WebrootAssistCanvas.js) ----

        // whether the canvas covers the page now: the drawer open on a conversation with a canvas the user has not hidden
        canvasShown() {
            const view = assist.canvasView(S().convo);
            // the drawer folded to the Canvas tab (a phone) or put aside by Open in page still shows its canvas
            const visible = assist.shown() || S().folded === "canvas" || S().canvasPage;
            return !!(visible && view && !(S().convo.canvas && S().convo.canvas.hidden && !view.streaming));
        },
        // The canvas's modes (AS26), none of which moves the canvas (its frame would reload): a phone's Canvas tab folds the
        // drawer to a bar with the Chat and Canvas tabs; Open in page puts the drawer aside while the canvas has the page,
        // with Back to chat on its bar.
        canvasTab() { assist.fold("canvas"); },
        canvasPageMode() { S().canvasPage = true; S().open = false; },
        showCanvas() {
            const canvas = S().convo.canvas;
            if (canvas) canvas.hidden = false;
            assist.loadCanvas();
        },
        hideCanvas() { const canvas = S().convo.canvas; if (canvas) canvas.hidden = true; },
        // the dialect's renderer, loaded on the first canvas: the OpenUI Lang core, then the canvas library
        loadCanvas() {
            if (assist.canvasLoad) return assist.canvasLoad;
            S().canvasLoaded = false;
            assist.canvasLoad = moqui.loadScript("/libs/openui/lang-core.min.js", null, () => !!root.OpenUILang)
                .then(() => moqui.loadScript("/js/WebrootAssistCanvas.js", null, () => !!(assist.canvas && assist.canvas.component)))
                .then(() => { S().canvasLoaded = true; S().canvasError = ""; }, (err) => {
                    assist.canvasLoad = null;
                    S().canvasError = assist.labels.canvasFailed;
                    console.warn("the Assist canvas did not load", err);
                });
            return assist.canvasLoad;
        },
        // a canvas call with the canvas's id and version
        canvasCall(name, params) {
            const canvas = S().convo.canvas;
            if (!canvas) return Promise.reject({ status: 0, errors: "no canvas" });
            return assist.call(name, Object.assign({ artifactId: canvas.artifactId, version: canvas.version }, params), "POST");
        },
        // A turn a canvas makes (a Button's values, Adjust): shown as the user's message, answered as a turn.
        sendCanvasTurn(name, params, shown) {
            const convo = S().convo;
            const clientMessageId = assist.newId("m-");
            assist.addOutgoing(convo, clientMessageId, shown);
            const item = convo.items.find((other) => !other.messageId && other.clientMessageId === clientMessageId);
            if (item) item.local = "sending";
            return assist.canvasCall(name, Object.assign({ clientMessageId, clientId: assist.clientId, contextVersion: convo.contextVersion, shownMode: convo.mode }, params)).then((json) => {
                assist.turnAnswered(convo, clientMessageId, json, assist.ctx());
                if (json.queued || json.existing) assist.refresh();
                assist.ensureStream();
                return json;
            }, (err) => { assist.turnFailed(convo, clientMessageId, err.errors); S().error = err.errors; return null; });
        },
        // what a canvas asks: a Button's values to the agent, a Mutation the click runs, its state, its problems
        canvasAction(action) {
            if (!action) return null;
            if (action.kind === "arm") {
                // one click: the nonces its Mutations run with, each once (the server keeps them in the session)
                return assist.canvasCall("canvasAction", { kind: "arm", count: action.count || 1, activation: true })
                    .then((json) => { if (action.done) action.done(json.nonces || []); return json; }, (err) => { if (action.failed) action.failed(err.errors); return null; });
            }
            if (action.kind === "mutation") {
                const failed = (err) => { if (action.failed) action.failed(err && err.errors); return null; };
                const done = (json) => { if (action.done) action.done(json); return json; };
                // SEC-AI-02: the server answers the held write first (its path and parameters) and runs it only on the user's
                // OK of that very write: a new click's nonce and the write's hash
                return assist.canvasCall("canvasAction", { kind: "mutation", statement: action.statement, nonce: action.nonce, state: action.state || {},
                    activation: !!action.activation }).then((json) => {
                    if (!json || !json.confirm) return done(json);
                    return assist.confirmCanvasWrite(json.confirm).then((ok) => {
                        if (!ok) return done({ ok: false, error: assist.labels.canvasWriteCanceled });
                        return assist.canvasCall("canvasAction", { kind: "arm", count: 1, activation: true }).then((armed) =>
                            assist.canvasCall("canvasAction", { kind: "mutation", statement: action.statement, nonce: ((armed && armed.nonces) || [])[0],
                                state: action.state || {}, activation: true, confirm: json.confirm.argsHash })).then(done, failed);
                    });
                }, failed);
            }
            const text = action.message || "Submit";
            return assist.sendCanvasTurn("canvasAction", { kind: "continue", message: text, values: action.values || {}, form: action.form || null }, text);
        },
        // The held write of a canvas Button (SEC-AI-02), shown before it runs as an approval card shows one: what it saves
        // (the transition and its path) and every parameter. Resolves true on the user's OK, false otherwise.
        confirmCanvasWrite(confirm) {
            const vm = moqui.webrootVue;
            const open = vm && vm.$q && vm.$q.dialog ? (o) => vm.$q.dialog(o) : root.Quasar && root.Quasar.Dialog ? (o) => root.Quasar.Dialog.create(o) : null;
            if (!open) return Promise.resolve(false);
            const esc = (text) => String(text == null ? "" : text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
            const method = String(confirm.method || "POST").toUpperCase();
            const rows = Object.entries(confirm.parameters || {}).map(([name, value]) => "<div><b>" + esc(name) + "</b>: " + esc(value) + "</div>");
            const message = "<div data-assist-canvas-confirm-path>" + esc(method + " " + (confirm.path || "")) + "</div>"
                + (rows.length ? "<div class=\"q-mt-sm\" data-assist-canvas-confirm-parameters>" + rows.join("") + "</div>" : "<div class=\"q-mt-sm\">" + esc(assist.labels.canvasWriteNone) + "</div>");
            const hidden = hiddenSaid(confirm.hidden, assist.labels);
            return new Promise((resolve) => {
                open({ title: esc(assist.labels.canvasWriteTitle.replace("{transition}", confirm.transition || "this write")),
                    message: message + (hidden ? "<div class=\"q-mt-sm text-warning\" data-assist-canvas-confirm-hidden>" + esc(hidden) + "</div>" : ""), html: true, persistent: true,
                    ok: { label: assist.labels.save, color: "primary", unelevated: true, noCaps: true }, cancel: { label: assist.labels.cancel, flat: true, noCaps: true } })
                    .onOk(() => resolve(true)).onCancel(() => resolve(false)).onDismiss(() => resolve(false));
            });
        },
        canvasAdjust(text, notices) {
            const value = String(text || "").trim();
            if (!value) return Promise.resolve(null);
            return assist.sendCanvasTurn("canvasAdjust", { text: value, notices: (notices || []).map((one) => one.problem || one.message || String(one)) }, value);
        },
        canvasState(values) {
            if (assist.canvasStateTimer) clearTimeout(assist.canvasStateTimer);
            assist.canvasStateTimer = setTimeout(() => {
                assist.canvasStateTimer = null;
                assist.canvasCall("canvasState", { state: values || {} }).catch(() => {});
            }, 1000);
        },
        closeCanvas() {
            const canvas = S().convo.canvas;
            if (!canvas) return;
            canvas.closed = true;
            if (S().folded === "canvas" || S().canvasPage) assist.openDrawer();
            assist.canvasCall("canvasState", { closed: true }).catch(() => {});
        },
        // the page's problems once a render settles: the server maps them to the skill's sections, keeps the new ones and
        // may ask the agent to fix them (a turn)
        canvasProblems(problems) {
            const canvas = S().convo.canvas;
            if (!canvas || !problems || !problems.length) return;
            canvas.reported = problems;
            assist.canvasCall("canvasProblems", { problems, clientId: assist.clientId, shownMode: S().convo.mode }).then((json) => {
                if (S().convo.canvas && S().convo.canvas.artifactId === canvas.artifactId) S().convo.canvas.problems = json.problems || [];
                if (json.revalidation) { assist.refresh(); assist.ensureStream(); }
            }, () => {});
        },

        // ---- sending ----

        // A message: a / command, else a turn (queued on the server while the run works). `typed` only for what the user wrote
        // (the composer): a button's text is not their words, and says nothing of itself. `heard` while it listened for its
        // name, where another person may have spoken.
        send(text, typed, heard) {
            const value = String(text || "").trim();
            if (!value) return Promise.resolve(null);
            const command = assist.parseCommand(value, { admin: assist.isAdmin() });
            if (command) return Promise.resolve(assist.runCommand(Object.assign(command, { typed: !!typed })));
            // those offered to the user are opened by their name only (openAt), and none of them is picked: the server would
            // take the default agent, which is not theirs
            if (S().bootstrap && !S().convo.conversationId && !S().agentId) {
                S().error = assist.labels.noAgentHere;
                if (!S().draft) S().draft = value;
                return Promise.resolve(null);
            }
            const limits = assist.limits();
            if (value.length > limits.maxMessageChars) { S().error = "At most " + limits.maxMessageChars + " characters"; return Promise.resolve(null); }
            if (S().attachments.some((file) => file.status === "uploading")) { S().error = assist.labels.waitUploads; return Promise.resolve(null); }
            const files = S().attachments.filter((file) => file.status === "ready");
            S().attachments = [];
            const web = S().webContext;
            S().webContext = null;
            const clientMessageId = assist.newId("m-");
            assist.addOutgoing(S().convo, clientMessageId, value, files);
            if (typed) Object.assign(S().convo.items[S().convo.items.length - 1], { typed: true }, heard ? { heard: true } : {});
            return assist.sendTurn(clientMessageId, value, files.filter((file) => !file.document).map((file) => file.attachmentId), web,
                files.filter((file) => file.document).map((file) => file.document));
        },
        sendTurn(clientMessageId, text, attachmentIds, webContext, documents) {
            const convo = S().convo;
            S().error = "";
            convo.followHeld = false;
            const params = assist.turnParams({ text, clientMessageId, clientId: assist.clientId, conversationId: convo.conversationId,
                contextVersion: convo.contextVersion, state: assist.currentPageState(), agentId: S().agentId, tier: S().tier, attachments: attachmentIds, documents,
                webContext });
            const item = convo.items.find((other) => !other.messageId && other.clientMessageId === clientMessageId);
            if (item) item.local = "sending";
            const mode = assist.modes ? assist.modes.toTurn(convo, params) : null;
            if (assist.privacy) assist.privacy.toTurn(convo, params);
            if (assist.auto) assist.auto.toTurn(item, params);
            const key = convo.key;
            return assist.call("turn", params, "POST").then((json) => {
                if (convo.key !== key) return json;
                // what openAt was given is for the first turn (a retry of it too): the user may be on another page by now
                assist.openedAt = null;
                assist.turnAnswered(convo, clientMessageId, json, assist.ctx());
                if (assist.modes) assist.modes.turnAnswered(convo, params, json, mode);
                if (assist.privacy) assist.privacy.turnAnswered(convo, params);
                keep("sessionStorage", "moqui.assist.conversation", convo.conversationId);
                // a queued message's input id, and an earlier send's run, come from the conversation
                // A run that ended before this answer has no stream; the conversation carries its persisted failure reason.
                const ended = assist.isEnded(json.state);
                if (json.queued || json.existing || ended) assist.refresh();
                if (ended) assist.refreshTasks();
                assist.ensureStream();
                return json;
            }, (err) => {
                if (convo.key !== key) return null;
                assist.turnFailed(convo, clientMessageId, err.errors);
                if (assist.modes) assist.modes.turnFailed(convo, params);
                if (assist.auto) assist.auto.changed(err);
                S().error = err.errors;
                return null;
            });
        },
        // a message not sent: the same send again, with its clientMessageId (the server answers a repeat as the first)
        resend(clientMessageId) {
            const item = S().convo.items.find((other) => !other.messageId && other.clientMessageId === clientMessageId);
            if (!item) return Promise.resolve(null);
            return assist.sendTurn(clientMessageId, item.parts.filter((part) => part.kind === "text").map((part) => part.text).join("\n"), item.attachmentIds, null, item.documents);
        },
        dropLocal(clientMessageId) {
            const convo = S().convo;
            const index = convo.items.findIndex((other) => !other.messageId && other.clientMessageId === clientMessageId);
            if (index >= 0) convo.items.splice(index, 1);
        },
        runCommand(command) {
            const convo = S().convo;
            const note = (text) => convo.notes.push({ key: "note:" + assist.newId(), text });
            if (command.error) { note("/" + command.name + ": " + command.error); return null; }
            const go = (path) => { assist.vm.setUrl(path); };
            switch (command.name) {
                case "new": assist.newConversation(); break;
                case "tier": S().tier = command.arg; if (assist.auto) assist.auto.tierPicked(); note(assist.labels.tier + ": " + command.arg); break;
                case "help": note(assist.labels.help + (assist.modes ? assist.modes.help() : "") + (assist.isAdmin() ? " " + assist.labels.adminHelp : "")); break;
                case "skill": {
                    // an @name loads the skill on the server, after the message (a synthetic skill call)
                    const parts = command.arg.split(/\s+/);
                    const text = "@" + parts[0].replace(/^@/, "") + (parts.length > 1 ? " " + parts.slice(1).join(" ") : "");
                    const clientMessageId = assist.newId("m-");
                    assist.addOutgoing(convo, clientMessageId, text);
                    if (command.typed) convo.items[convo.items.length - 1].typed = true;
                    return assist.sendTurn(clientMessageId, text);
                }
                case "prompt": go("/qapps/system/Llm/PromptPreview"); break;
                case "tools": go("/qapps/system/Llm/Tools"); break;
                case "usage": go("/qapps/system/Llm/Usage"); break;
                case "context": note(JSON.stringify(assist.currentPageState(), null, 2)); break;
                case "skills":
                    assist.call("mentions", { kind: "skills", q: command.arg }).then((json) => note((json.items || []).map((item) => item.name + (item.description ? " — " + item.description : "")).join("\n") || "-"));
                    break;
                default: return assist.modes ? assist.modes.run(command) : null;
            }
            return null;
        },
        stop() {
            const runId = S().convo.activeRunId;
            if (!runId) return Promise.resolve(null);
            return assist.call("cancel", { runId }, "POST").then((json) => {
                const run = assist.runOf(S().convo, runId);
                if (json.state) { run.state = json.state; run.statusId = json.statusId; }
                if (assist.isEnded(run.state)) { S().convo.activeRunId = null; assist.endStreaming(S().convo, runId); }
                return json;
            }, (err) => { S().error = err.errors; });
        },
        retry() {
            const convo = S().convo;
            if (!convo.conversationId) return Promise.resolve(null);
            const params = { conversationId: convo.conversationId, clientMessageId: assist.newId("m-"), clientId: assist.clientId, contextVersion: convo.contextVersion,
                shownMode: convo.mode, state: assist.currentPageState() };
            if (S().tier) params.tier = S().tier;
            if (assist.page) params.pageView = assist.page.version;
            return assist.call("retry", params, "POST").then((json) => {
                assist.turnAnswered(convo, params.clientMessageId, json, assist.ctx());
                assist.refresh();
                return json;
            }, (err) => { S().error = err.errors; if (assist.auto) assist.auto.changed(err); });
        },
        feedback(messageId, rating, note) {
            return assist.call("feedback", { messageId, rating: rating || "", note: note || "" }, "POST").then((json) => {
                const item = S().convo.items.find((other) => other.messageId === messageId);
                if (item) item.feedback = json.feedback || null;
            }, (err) => { S().error = err.errors; });
        },
        // "Follow here": this tab applies the agent's page actions; release gives them up
        followHere(release) {
            const convo = S().convo;
            if (!convo.conversationId) return Promise.resolve(null);
            return assist.call("follow", { conversationId: convo.conversationId, clientId: assist.clientId, contextVersion: convo.contextVersion, release: release ? true : null }, "POST")
                .then((json) => {
                    if (json.follow) {
                        convo.follow = { clientId: json.follow.clientId || null, contextVersion: Number(json.follow.contextVersion) || 0, following: !!json.following };
                        convo.contextVersion = Math.max(convo.contextVersion, convo.follow.contextVersion);
                    }
                    return json;
                }, (err) => { S().error = err.errors; });
        },

        // ---- cards ----

        busy(key, promise) {
            S().busy = Object.assign({}, S().busy, { [key]: true });
            const done = () => { const next = Object.assign({}, S().busy); delete next[key]; S().busy = next; };
            promise.then(done, done);
            return promise;
        },
        // a decision: approve (with edited arguments), reject with feedback, or edit (Edit in screen: this tab follows the hand-off)
        decide(card, decision, extra) {
            // the form opens in this page, which holds what the user has not saved: they save or clear that first
            if (decision === "edit" && assist.page && assist.page.unsaved().length) { S().error = assist.labels.editUnsaved; return Promise.resolve(null); }
            const params = Object.assign({ approvalId: card.approvalId, decision }, extra);
            if (decision === "edit") { params.clientId = assist.clientId; params.contextVersion = S().convo.contextVersion; }
            return assist.busy("approval:" + card.approvalId, assist.call("decide", params, "POST").then((json) => {
                const own = S().convo.approvals[card.approvalId];
                if (own) Object.assign(own, { status: json.status || own.status, handoffId: json.handoffId || own.handoffId || null });
                if (decision === "edit") {
                    // the hand-off's page events carry the owner and version the server took: this tab's
                    assist.takeFollow(S().convo, json.follow || { clientId: assist.clientId, contextVersion: S().convo.contextVersion });
                    if (!S().followOn) assist.setFollowOn(true);
                }
                if (decision === "approve" && card.document && !card.document.once) assist.grants();
                assist.resume();
                // a worker's is no card of this thread once it is decided
                if (assist.workers && assist.workers.isWorkers(S().convo, card)) assist.refresh();
                return json;
            }, (err) => {
                S().error = err.errors;
                if (err.status === 409 || err.status === 404) assist.refresh();
            }));
        },
        // the documents the agent may change here without asking, read again; with `end`, the id of one, it ends first
        grants(end) {
            const convo = S().convo;
            if (!convo.conversationId) return Promise.resolve(null);
            const params = Object.assign({ conversationId: convo.conversationId }, end ? { end } : {});
            return assist.busy("grant:" + (end || ""), assist.call("grants", params, end ? "POST" : "GET").then((json) => { convo.grants = json.grants || []; return json; },
                (err) => { S().error = err.errors; if (err.status === 404) assist.refresh(); return null; }));
        },
        // undo a call of a screen's tool, once; what the tool says it left is a note
        takeBack(approval) {
            const convo = S().convo;
            return assist.busy("takeBack:" + approval.approvalId, assist.call("takeBack", { toolCallId: approval.toolCallId }, "POST").then((json) => {
                approval.takeBack = "done";
                approval.status = json.status || approval.status;
                (json.messages || []).forEach((text, index) => convo.notes.push({ key: "note:back:" + approval.approvalId + ":" + index, text }));
                return json;
            }, (err) => { S().error = err.errors; if (err.status === 409) assist.refresh(); return null; }));
        },
        preview(card) {
            return assist.busy("preview:" + card.approvalId, assist.call("preview", { approvalId: card.approvalId }, "POST").then((json) => {
                const own = S().convo.approvals[card.approvalId];
                if (own) own.preview = json.preview || null;
            }, (err) => { S().error = err.errors; }));
        },
        // a question's answer: {choices | choice | values | text}
        answer(card, answer) {
            const params = Object.assign({ runId: card.runId || S().convo.activeRunId, questionId: card.questionId }, answer);
            return assist.busy("question:" + card.questionId, assist.call("answer", params, "POST").then((json) => {
                const own = S().convo.questions[card.questionId];
                if (own) own.status = "answered";
                assist.resume();
                if (assist.workers && assist.workers.isWorkers(S().convo, card)) assist.refresh();
                return json;
            }, (err) => {
                S().error = err.errors;
                if (err.status === 409) assist.refresh();
            }));
        },
        // a hand-off's Skip, or the user leaving its page: the run goes on with that
        abandonHandoff(handoff, reason) {
            if (!assist.watching(handoff)) return Promise.resolve(null);
            handoff.status = "abandoning";
            return assist.call("submitted", { handoffId: handoff.handoffId, abandoned: reason || "skipped" }, "POST").then((json) => {
                handoff.status = json.status || "abandoned";
                assist.resume();
            }, (err) => { handoff.status = "watching"; S().error = err.errors; });
        },
        // a hand-off's "Let Assist save it": the watch goes back to its approval, and the run saves what it proposed
        returnHandoff(handoff) {
            if (!assist.watching(handoff)) return Promise.resolve(null);
            handoff.status = "returning";
            return assist.call("returnHandoff", { handoffId: handoff.handoffId }, "POST").then((json) => {
                handoff.status = json.status || "returned";
                assist.resume();
            }, (err) => { handoff.status = "watching"; S().error = err.errors; });
        },
        // Whether the user changed a field of a hand-off's form from the value Assist proposed (forms as gatherForms gives them).
        handoffEdited(handoff, forms) {
            if (!handoff || !handoff.form) return false;
            const form = (forms || []).find((one) => one && (one.name === handoff.form || one.id === handoff.form));
            if (!form) return false;
            return (handoff.values || []).some((value) => {
                const now = assist.valueText((form.values || {})[value.field]);
                return now !== null && now !== (value.value === null || value.value === undefined ? "" : String(value.value));
            });
        },
        // a hand-off still waits for the user's save (a refused save keeps it watching)
        watching(handoff) { return !!handoff && (handoff.status === "watching" || handoff.status === "failed"); },
        // after the user acted on a paused run: its stream again from where it stopped
        resume() { setTimeout(() => assist.ensureStream(true), 50); },

        // ---- the stream ----

        // the stream of the active run, while the tab is visible and the run is not waiting for the user (force: it may go on now)
        ensureStream(force) {
            const convo = S().convo;
            const runId = convo.activeRunId;
            const doc = root.document;
            if (!runId || (doc && doc.visibilityState === "hidden")) return;
            const run = convo.runs[runId];
            if (!force && assist.waitsForUser(run) && assist.stream === null) {
                // a paused run's events up to now (cards made while this tab was away)
                assist.catchUp(runId);
                return;
            }
            if (assist.stream && assist.stream.runId === runId) return;
            assist.openStream(runId);
        },
        openStream(runId) {
            assist.closeStream();
            if (!root.fetch || !root.TextDecoder) { assist.startPolling(runId); return; }
            const controller = root.AbortController ? new root.AbortController() : null;
            const stream = { runId, controller, attempts: (assist.lastStream && assist.lastStream.runId === runId ? assist.lastStream.attempts : 0) };
            assist.stream = stream;
            assist.lastStream = stream;
            S().streaming = true;
            const after = Number(S().convo.seq[runId]) || 0;
            const url = assist.base() + assist.paths().events.replace("{runId}", encodeURIComponent(runId)) + "?after=" + after;
            root.fetch(url, { headers: { Accept: "text/event-stream", "Last-Event-ID": String(after) }, credentials: "same-origin", signal: controller ? controller.signal : undefined })
                .then((response) => {
                    if (!response.ok || !response.body) throw { status: response.status };
                    const reader = response.body.getReader();
                    const decoder = new root.TextDecoder();
                    let buffer = "";
                    const pump = () => reader.read().then((chunk) => {
                        if (chunk.done || assist.stream !== stream) return null;
                        buffer += decoder.decode(chunk.value, { stream: true });
                        const parsed = assist.parseSse(buffer);
                        buffer = parsed.rest;
                        // a stream that brings events is a good one: its next end starts the back-off over
                        if (parsed.events.length) stream.attempts = 0;
                        parsed.events.forEach((frame) => { if (assist.stream === stream) assist.dispatch(runId, assist.frameEvent(frame)); });
                        return pump();
                    });
                    return pump();
                })
                .then(() => assist.streamEnded(stream, null), (err) => assist.streamEnded(stream, err));
        },
        closeStream() {
            const stream = assist.stream;
            assist.stream = null;
            S().streaming = false;
            if (stream && stream.controller) { try { stream.controller.abort(); } catch (err) { /* closed */ } }
        },
        // The stream ended: after a pause or the run's end nothing; else again from the last sequence, and after a refusal
        // (503 when the node streams too many, or no stream at all) polling events.json each second.
        streamEnded(stream, err) {
            if (assist.stream !== stream) return;
            assist.stream = null;
            S().streaming = false;
            const convo = S().convo;
            const run = convo.runs[stream.runId];
            if (convo.activeRunId !== stream.runId || !run || assist.waitsForUser(run) || assist.isEnded(run.state)) return;
            stream.attempts += 1;
            if ((err && (err.status === 503 || err.status === 0 || err.status === undefined)) || stream.attempts > 3) assist.startPolling(stream.runId);
            else if (err && err.status === 404) assist.refresh();
            else setTimeout(() => { if (!assist.stream && S().convo.activeRunId === stream.runId) assist.openStream(stream.runId); }, assist.backoff(stream.attempts));
        },
        // the wait before the attempts-th try again: 500 ms doubling, at most 15 s
        backoff(attempts) { return Math.min(15000, 500 * Math.pow(2, Math.max(0, (Number(attempts) || 1) - 1))); },
        // events.json while the run works and the stream cannot be had: each second while events come, slower (to 5 s) while
        // none do; it stops when the run ends or waits for the user (the catch-up's state says so) or the tab is hidden
        startPolling(runId) {
            if (assist.pollTimer) return;
            S().polling = true;
            let wait = 1000;
            const stop = () => { clearTimeout(assist.pollTimer); assist.pollTimer = null; S().polling = false; };
            const tick = () => {
                const convo = S().convo;
                const run = convo.runs[runId];
                const doc = root.document;
                if (convo.activeRunId !== runId || !run || assist.isEnded(run.state) || assist.waitsForUser(run) || (doc && doc.visibilityState === "hidden")) { stop(); return; }
                const before = Number(convo.seq[runId]) || 0;
                assist.catchUp(runId).then(() => {
                    if (!assist.pollTimer) return;
                    wait = (Number(S().convo.seq[runId]) || 0) > before ? 1000 : Math.min(5000, wait * 2);
                    assist.pollTimer = setTimeout(tick, wait);
                });
            };
            assist.pollTimer = setTimeout(tick, 0);
        },
        // the stored events after the run's last sequence (events.json), in order; again while more wait
        catchUp(runId) {
            if (assist.catching) { assist.catchAgain = true; return Promise.resolve(); }
            assist.catching = true;
            const after = Number(S().convo.seq[runId]) || 0;
            const url = assist.base() + assist.paths().catchUp.replace("{runId}", encodeURIComponent(runId));
            return moqui.request(url, { params: { after: String(after) } }).then((result) => {
                const json = result.json || {};
                (json.events || []).forEach((event) => assist.dispatch(runId, event, true));
                assist.catching = false;
                // the run's state as the server has it: an end or a pause the events did not bring (polling stops on it)
                const run = S().convo.runs[runId];
                if (run && json.state && run.state !== json.state && (assist.isEnded(json.state) || assist.isPaused(json.state))) {
                    run.state = json.state;
                    run.statusId = json.statusId || run.statusId;
                    if (assist.isEnded(json.state)) { if (S().convo.activeRunId === runId) S().convo.activeRunId = null; assist.endStreaming(S().convo, runId); assist.refresh(); }
                    S().convo.status = assist.statusOf(S().convo);
                }
                const more = (json.events || []).length >= 1000 || assist.catchAgain;
                assist.catchAgain = false;
                if (more && Number(S().convo.seq[runId]) > after) return assist.catchUp(runId);
                return null;
            }, (err) => {
                assist.catching = false;
                assist.catchAgain = false;
                if (err && err.status === 404) assist.refresh();
            });
        },
        // one event into the store, and its effects
        dispatch(runId, event, fromCatchUp) {
            if (!event) return;
            const effects = assist.apply(S().convo, runId, event, assist.ctx());
            effects.forEach((effect) => {
                if (effect.kind === "gap") { if (!fromCatchUp) assist.catchUp(effect.runId); }
                else if (effect.kind === "follow") assist.enqueueFollow(effect.runId, effect.event);
                else if (effect.kind === "refresh") assist.refresh();
                else if (effect.kind === "ended") {
                    assist.refreshTasks();
                    assist.refresh();
                    // the run's text came before its end (the stream's order, and the catch-up's), so it is read now
                    assist.answered(effect.runId);
                }
                else if (effect.kind === "paused") assist.refreshTasks();
                else if (effect.kind === "canvas") assist.showCanvas();
            });
            if (event.type === "approval.requested" || event.type === "question.asked") assist.refreshTasks();
            if (event.type === "handoff.done" && event.payload) assist.clearSave(event.payload.handoffId);
        },
        // A run signal of the notification socket (topic AgentRun, to every tab of the user): the tasks badge again, and the
        // conversation of this tab again when it is about it and this tab does not stream it.
        onSignal(message) {
            let payload = message && message.message !== undefined ? message.message : message;
            if (typeof payload === "string") { try { payload = JSON.parse(payload); } catch (err) { payload = {}; } }
            payload = payload || {};
            assist.refreshTasks();
            const convo = S().convo;
            if (!convo.conversationId) return;
            const ours = (payload.conversationId && String(payload.conversationId) === convo.conversationId) || (payload.runId && convo.runs[String(payload.runId)]);
            // another tab chose a mode: the conversation is read, whatever this tab streams
            if (ours && payload.event === "mode.chosen" && assist.modes) { if (assist.modes.heard(convo, payload.mode)) assist.refresh(); return; }
            // another tab made it private, or took that back
            if (ours && payload.event === "private.changed" && assist.privacy) { assist.privacy.heard(convo, payload.private); return; }
            // another tab ended a leave, or took a call back
            if (ours && (payload.event === "grants.changed" || payload.event === "approval.takenBack")) { assist.refresh(); return; }
            if (ours && !(assist.stream && assist.stream.runId === String(payload.runId))) assist.refresh();
        },
        onVisibility() {
            const doc = root.document;
            if (doc && doc.visibilityState === "hidden") { assist.closeStream(); return; }
            if (S().convo.activeRunId) assist.catchUp(S().convo.activeRunId).then(() => assist.ensureStream());
            // the mode may have changed elsewhere while no signal came here
            if (S().convo.conversationId && assist.modes && assist.modes.list().length) assist.refresh();
            assist.refreshTasks();
        },
        refreshTasks() {
            clearTimeout(assist.tasksTimer);
            assist.tasksTimer = setTimeout(() => {
                if (!S().available) return;
                assist.call("tasks").then((json) => {
                    S().tasks = json;
                    S().taskCount = Number(json.counts && json.counts.waiting) || 0;
                }, () => {});
            }, 300);
        },
        // The params of GET conversations for the history: its search, its filter (all, record, running, waiting) and page;
        // null for the record filter when the page names no record.
        historyParams(history, record, pageIndex) {
            const params = { search: history.search || null, pageSize: 50, pageIndex: pageIndex || 0 };
            const filter = history.filter || "all";
            if (filter === "record") {
                if (!record || !record.entity || record.id === undefined || record.id === null || record.id === "") return null;
                Object.assign(params, { filter, recordEntityName: record.entity, recordId: String(record.id) });
            } else if (filter !== "all") params.filter = filter;
            return params;
        },
        // the history's first page, or with more the next one after it
        loadHistory(more) {
            const history = S().history;
            const pageIndex = more ? (history.pageIndex || 0) + 1 : 0;
            const params = assist.historyParams(history, assist.pageRecord(), pageIndex);
            if (!params) { history.list = []; history.hasMore = false; history.pageIndex = 0; return Promise.resolve(null); }
            history.loading = true;
            return assist.call("conversations", params).then((json) => {
                const rows = json.conversations || [];
                history.list = more ? history.list.concat(rows) : rows;
                history.pageIndex = pageIndex;
                history.hasMore = !!json.hasMore;
                history.loading = false;
            }, (err) => { history.loading = false; S().error = err.errors; });
        },
        // a conversation's new title (the open one's header too)
        renameConversation(item, title) {
            const text = String(title || "").trim();
            if (!text || text === item.title) return Promise.resolve(null);
            return assist.call("renameConversation", { conversationId: item.conversationId, title: text }, "POST").then((json) => {
                item.title = json.title;
                if (S().convo.conversationId === item.conversationId) S().convo.title = json.title;
                return json;
            }, (err) => { S().error = err.errors; });
        },
        // a conversation bound to the page's record, or with attach false taken off it
        attachConversation(item, attach) {
            const record = assist.pageRecord();
            const params = { conversationId: item.conversationId, attach: attach !== false };
            if (params.attach) {
                if (!record || !record.entity || !record.id) return Promise.resolve(null);
                Object.assign(params, { recordEntityName: record.entity, recordId: String(record.id) });
            }
            return assist.call("attachConversation", params, "POST").then((json) => {
                item.recordEntityName = json.recordEntityName;
                item.recordId = json.recordId;
                return json;
            }, (err) => { S().error = err.errors; });
        },
        // a conversation's transcript as a Markdown file (the server's: turns, answers and approvals, redacted)
        exportConversation(item) {
            return assist.call("exportConversation", { conversationId: item.conversationId }, "POST").then((json) => {
                if (root.Blob && moqui.saveBlob) moqui.saveBlob(json.fileName || "conversation.md", new root.Blob([json.markdown || ""], { type: "text/markdown;charset=utf-8" }));
                return json;
            }, (err) => { S().error = err.errors; });
        },
        // whether a history row is bound to the page's record
        onPageRecord(item) {
            const record = assist.pageRecord();
            return !!(record && item && item.recordEntityName === record.entity && String(item.recordId) === String(record.id));
        },

        // ---- the page ----

        // the page shown now as it is, for the user's own eyes: nothing is left out as for the agent
        pageNow() {
            const context = (assist.vm && assist.vm.screenContext) || {};
            return { path: context.path || "", parameters: context.parameters || {} };
        },
        // the page state of now (docs/ai/Assist.md "The page state")
        currentPageState() {
            const vm = assist.vm;
            if (!vm) return {};
            const forms = assist.gatherForms();
            // what is found by is as confidential as what is shown: a parameter or a filter of a field kept from AI stays here
            const kept = { aiOff: assist.page ? assist.page.offNames() : [] };
            const open = (values) => Object.fromEntries(Object.entries(values || {}).filter(([name]) => !assist.isAiOff(kept, name)));
            const reader = assist.page ? assist.page.reader() : null;
            const context = Object.assign({}, vm.screenContext);
            context.parameters = open(context.parameters);
            if (Array.isArray(context.filters)) context.filters = context.filters.map((filter) => Object.assign({}, filter, { parameters: open(filter.parameters) }))
                .filter((filter) => Object.keys(filter.parameters).length);
            // what the page opened Assist with (openAt), by the rules of what a component shows
            const opened = assist.openedAt && assist.openedAt.key === S().convo.key ? assist.openedAt.state : null;
            const given = opened ? assist.screenState([{ state: opened, $el: { isConnected: true } }], () => "", kept, assist.secretFields()) : {};
            const shown = reader ? assist.screenState(moqui.screenStates, reader.why, kept, assist.secretFields()) : {};
            return assist.pageState(context, { title: vm.ScreenTitle, forms: assist.follow.unsaved(forms, assist.secretFields(), assist.limits()),
                dialogs: assist.openDialogs(), state: Object.assign({}, given, shown, given) });
        },
        // The registered forms of the page and its open dialogs, in DOM order, as follow.locate and follow.unsaved read them.
        gatherForms() {
            const vm = assist.vm;
            const doc = root.document;
            if (!vm || !doc) return [];
            // Whether a form may go to AI is told as for the outline of the page, by one function (js/WebrootAssistPage.js): its
            // place, a dialog's own place too. Without that nothing is in reach.
            const reader = assist.page ? assist.page.reader() : null;
            const out = [];
            (moqui.screenForms || []).forEach((form) => {
                const el = form.$refs && form.$refs.qForm ? form.$refs.qForm.$el : form.$el;
                if (!el || !el.isConnected || !el.querySelectorAll) return;
                const type = form.$options && form.$options.name ? form.$options.name : "";
                if (type === "mCheckboxSet") return;
                const attrs = form.$attrs || {};
                const name = String(attrs.name || form.name || attrs.id || el.id || "");
                if (!name) return;
                const dialogEl = el.closest(".q-dialog");
                const types = {};
                const secret = [];
                el.querySelectorAll("input[name], textarea[name], select[name]").forEach((input) => {
                    const fieldName = input.getAttribute("name");
                    if (fieldName && reader && assist.page.secret(input) && secret.indexOf(fieldName) < 0) secret.push(fieldName);
                    if (fieldName && !types[fieldName]) types[fieldName] = String(input.type || input.tagName || "").toLowerCase();
                });
                const fields = Object.keys(form.fields || {});
                Object.keys(types).forEach((fieldName) => { if (fields.indexOf(fieldName) < 0) fields.push(fieldName); });
                // ai-opt-out (the macros' data-ai-opt-out): a form in an opted-out section or screen, and the opted-out fields' names
                const why = reader ? reader.why(el) : "not known";
                const aiOffAll = !!why;
                const aiOff = [];
                el.querySelectorAll("[data-ai-field]").forEach((box) => {
                    const fieldName = box.getAttribute("data-ai-field");
                    if (fieldName && aiOff.indexOf(fieldName) < 0) aiOff.push(fieldName);
                });
                // never Assist's own content, wherever it is (data-assist-self)
                const inReach = !why || /kept from AI$/.test(why);
                out.push({ name, id: el.id || String(attrs.id || name), dialog: dialogEl ? assist.dialogIdOf(dialogEl) : null, inReach, fields, types, secret, aiOff, aiOffAll,
                    multi: !!(form.fields && form.fields._isMulti === "true"), kind: type === "mFormLink" ? "link" : type === "mFormList" ? "list" : "form",
                    values: form.fields || {}, original: form.fieldsOriginal || {}, action: form.action || attrs.action || "", vm: form, el });
            });
            out.sort((left, right) => (left.el === right.el ? 0 : (left.el.compareDocumentPosition(right.el) & 4 ? -1 : 1)));
            return out;
        },
        dialogIdOf(dialogEl) {
            if (dialogEl.id) return dialogEl.id;
            const inner = dialogEl.querySelector("[id]");
            return inner ? inner.id : "";
        },
        openDialogs() {
            const doc = root.document;
            if (!doc) return [];
            return Array.from(doc.querySelectorAll(".q-dialog")).filter((el) => !el.querySelector("#m-palette, #m-keys-help, " + SELF))
                .map((el) => assist.dialogIdOf(el)).filter((id) => !!id);
        },

        // The user's own navigation (the URL listener; an agent's ui.navigate sets agentNav): the page version goes up at once,
        // so page actions minted before the server hears of it are dropped, and context reports the page once it has loaded.
        // A hand-off whose page the user leaves is abandoned.
        onUrl(url) {
            if (assist.agentNav) return;
            // a link to a conversation followed in the page (a reminder's)
            const link = assist.workers ? assist.workers.linkOf(url) : null;
            if (link) assist.workers.openAt(link.conversationId, link.taskId);
            // a navigation the page makes by itself just after the agent's (a redirect), with no input of the user's between
            if (assist.agentNavAt && Date.now() - assist.agentNavAt < 1500 && assist.lastInputAt < assist.agentNavAt) return;
            const convo = S().convo;
            if (!convo.conversationId) return;
            convo.followHeld = false;
            assist.nextContextVersion(convo);
            assist.followQueue = [];
            const path = String(url || "").split("?")[0];
            Object.keys(convo.handoffs).forEach((key) => {
                const handoff = convo.handoffs[key];
                if (!assist.watching(handoff) || handoff.clientId !== assist.clientId) return;
                const handoffPath = assist.safePath(handoff.path, null);
                const samePage = handoffPath.ok && handoffPath.url.split("?")[0] === path;
                if (!samePage && Date.now() - assist.lastSaveOk > 3000) assist.abandonHandoff(handoff, "navigated");
            });
            if (convo.follow.clientId && convo.follow.clientId !== assist.clientId) return;
            clearTimeout(assist.contextTimer);
            assist.settled().then(() => {
                assist.contextTimer = setTimeout(() => assist.postContext(), 200);
            });
        },
        // What the page's components show changed (the state of an m-screen-context): told while the agent works, so a tool asks of the
        // page as it is (which rows are not saved), and never as a navigation, which would take the agent's own screen along.
        // After it is still for stateWait ms (tests set it).
        stateWait: 500,
        pageStateChanged() {
            const convo = S().convo;
            if (!convo.conversationId || !convo.activeRunId || convo.follow.clientId !== assist.clientId) return;
            clearTimeout(assist.stateTimer);
            assist.stateTimer = setTimeout(() => assist.postContext(true), assist.stateWait);
        },
        postContext(stateOnly) {
            const convo = S().convo;
            if (!convo.conversationId) return Promise.resolve(null);
            return assist.call("context", { conversationId: convo.conversationId, clientId: assist.clientId, contextVersion: convo.contextVersion,
                ...(stateOnly === true ? { stateOnly: true } : {}), state: assist.currentPageState() }, "POST").then((json) => {
                if (json.follow) assist.takeFollow(convo, json.follow);
                return json;
            }, () => null);
        },
        // the page has loaded: no load running and the last navigation a moment ago (at most 8 s)
        settled() {
            const vm = assist.vm;
            const started = Date.now();
            return new Promise((resolve) => {
                const check = () => {
                    const quiet = vm && !vm.loading && !vm.currentLoadRequest && Date.now() - (vm.lastNavTime || 0) > 250;
                    if (quiet || Date.now() - started > 8000) resolve(); else setTimeout(check, 50);
                };
                check();
            });
        },
        enqueueFollow(runId, event) {
            assist.followQueue.push({ runId, event });
            assist.runFollow();
        },
        runFollow() {
            if (assist.followBusy) return;
            const next = assist.followQueue.shift();
            if (!next) return;
            assist.followBusy = true;
            // the page tool waits for the page itself (js/WebrootAssistPage.js)
            (next.event.type === "page.request" ? Promise.resolve() : assist.settled()).then(() => {
                if (next.event.type === "page.request") return assist.page.answer(next.runId, next.event);
                // the user may have moved meanwhile: the event must still be this page's
                if (!assist.follow.applies(S().convo, next.runId, next.event, assist.ctx())) return null;
                return assist.applyFollow(next.event);
            }).catch((err) => console.warn("Assist could not follow " + next.event.type, err)).then(() => {
                assist.followBusy = false;
                assist.runFollow();
            });
        },
        // one page action of the agent, on this page
        applyFollow(event) {
            const vm = assist.vm;
            const p = event.payload || {};
            const labels = labelsOf(vm);
            if (assist.shouldFold(event.type, { phone: assist.isPhone(), open: S().open, floated: !!assist.floatOf() })) assist.fold();
            if (event.type === "ui.navigate") {
                const checked = assist.safePath(p.path, p.parameters, { linkBase: vm.linkBasePath || "/qapps" });
                if (!checked.ok) { console.warn("Assist navigation refused: " + checked.error, p.path); return null; }
                // what the user typed and did not save is never thrown away: the page stays, and a chip leads there
                const held = !event.agreed && !!assist.page && assist.page.unsaved().length > 0;
                S().convo.followHeld = held;
                if (held) {
                    assist.addChip(S().convo, event);
                    S().announce = labels.heldUnsaved;
                    // a hand-off's form is not filled then: the run is told so and goes on, rather than wait for a save
                    const handoff = p.handoffId ? S().convo.handoffs[p.handoffId] : null;
                    if (handoff) { S().error = assist.labels.editUnsaved; assist.abandonHandoff(handoff, "their page holds other changes they have not saved, so the form was not opened or filled"); }
                    return null;
                }
                assist.agentNav = true;
                assist.agentNavAt = Date.now();
                try { vm.setUrl(checked.url); } finally { assist.agentNav = false; }
                // under a canvas the page moved out of sight: a chip says where ("Assist opened Orders [Show]")
                if (assist.canvasShown()) assist.addChip(S().convo, event);
                return null;
            }
            if (event.type === "ui.dialog") {
                const container = vm.activeContainers ? vm.activeContainers[p.id] : null;
                if (container) { if (p.open && container.show) container.show(); else if (!p.open && container.hide) container.hide(); }
                return null;
            }
            if (event.type === "handoff.started") return null;
            // a fill, focus or highlight: the forms may still be mounting after a navigation
            return assist.locateSoon(p).then((found) => {
                if (!found.ok) { if (found.reason !== "none") console.info("Assist did not " + event.type + " " + (p.field || "") + ": " + found.reason); return; }
                const target = found.form;
                if (event.type === "ui.fill" && found.field) {
                    target.vm.fields[found.field] = p.value === null || p.value === undefined ? "" : String(p.value);
                    if (assist.page) assist.page.filled(target.vm, found.field);
                    S().announce = labels.filled + ": " + (p.label || p.field);
                }
                assist.markField(target.el, found.field, event.type);
                const handoff = p.handoffId ? S().convo.handoffs[p.handoffId] : null;
                if (handoff) assist.markSave(handoff);
            });
        },
        locateSoon(target) {
            const started = Date.now();
            return new Promise((resolve) => {
                const tryIt = () => {
                    const found = assist.follow.locate(target, assist.gatherForms(), assist.secretFields());
                    if (found.ok || found.reason !== "none" || Date.now() - started > 3000) resolve(found); else setTimeout(tryIt, 100);
                };
                tryIt();
            });
        },
        // the field outlined and tagged "Assist" until it is focused or for 8 s (fill), focused (focus) or scrolled to (highlight)
        markField(formEl, field, kind) {
            const input = field ? formEl.querySelector('[name="' + String(field).replace(/["\\]/g, "") + '"]') : null;
            const box = input ? (input.closest(".q-field") || input) : formEl;
            if (box.scrollIntoView) box.scrollIntoView({ block: "nearest", behavior: "smooth" });
            if (kind === "ui.focus" && input && input.focus) { input.focus(); return; }
            // marked by attribute: the field's component sets its class again on each update, an attribute of ours stays
            const mark = kind === "ui.highlight" ? "data-assist-highlight" : "data-assist-touched";
            box.setAttribute(mark, field || "");
            const clear = () => {
                box.removeAttribute(mark);
                if (input) input.removeEventListener("focus", clear);
            };
            if (input) input.addEventListener("focus", clear);
            setTimeout(clear, TAG_FOR);
        },
        // the hand-off's form: its Save ringed (data-assist-save)
        markSave(handoff) {
            const forms = assist.gatherForms().filter((form) => assist.handoffMatches(handoff, form));
            forms.forEach((form) => form.el.querySelectorAll('button[type="submit"], input[type="submit"]').forEach((button) => {
                const target = button.closest(".q-btn") || button;
                target.setAttribute("data-assist-save", handoff.handoffId);
            }));
        },
        clearSave(handoffId) {
            const doc = root.document;
            if (!doc) return;
            doc.querySelectorAll('[data-assist-save="' + String(handoffId).replace(/["\\]/g, "") + '"]').forEach((el) => el.removeAttribute("data-assist-save"));
        },
        // An answered form (moqui.onFormAnswer): the user's own save of a hand-off of this tab is reported (submitted, a signal:
        // the server observes the save itself) with what the page saw, never the form's values.
        onFormAnswer(answer) {
            const convo = S().convo;
            const form = answer && answer.form;
            if (!form) return;
            const attrs = form.$attrs || {};
            const el = form.$refs && form.$refs.qForm ? form.$refs.qForm.$el : form.$el;
            const info = { name: attrs.name || form.name || "", id: (el && el.id) || attrs.id || "", action: form.action || attrs.action || "" };
            Object.keys(convo.handoffs).forEach((key) => {
                const handoff = convo.handoffs[key];
                if (!assist.watching(handoff) || !assist.handoffMatches(handoff, info)) return;
                const json = answer.json || {};
                if (answer.ok) assist.lastSaveOk = Date.now();
                // a signal only (the server observes the save itself): what the page saw, no form values
                assist.call("submitted", { handoffId: handoff.handoffId, ok: !!answer.ok, messageInfos: json.messageInfos || null, errors: json.errors || null,
                    validationErrors: json.validationErrors || null, screenUrl: json.screenUrl || null }, "POST").then((result) => {
                    if (result.status) handoff.status = result.status;
                    if (!assist.watching(handoff)) assist.clearSave(handoff.handoffId);
                    handoff.lastOk = !!answer.ok;
                    assist.resume();
                }, (err) => { S().error = err.errors; });
            });
        },

        // ---- suggested prompts and response actions (GET prompts) ----

        // GET prompts for the page once it has settled (debounced), while the drawer is open; again only when the page, its
        // record or the agent changed
        schedulePrompts() {
            if (!S().available || S().off.prompts || !assist.shown()) return;
            clearTimeout(assist.promptsTimer);
            assist.promptsTimer = setTimeout(() => assist.settled().then(() => assist.loadPrompts()), 400);
        },
        loadPrompts(force) {
            const vm = assist.vm;
            if (!vm || S().off.prompts) return Promise.resolve(null);
            const params = assist.promptParams(vm.screenContext, S().convo.agentId || S().agentId);
            const key = assist.promptKey(params);
            if (!force && key === S().prompts.key) return Promise.resolve(null);
            S().prompts.key = key;
            return assist.call("prompts", params).then((json) => {
                if (S().prompts.key !== key) return;
                S().prompts.list = Array.isArray(json.prompts) ? json.prompts.slice(0, 8) : [];
                S().prompts.actions = Array.isArray(json.responseActions) ? json.responseActions : null;
                S().prompts.pageActions = Array.isArray(json.pageActions) ? json.pageActions : [];
            }, (err) => { if (!assist.turnOff("prompts", err)) S().prompts.key = ""; });
        },
        // a chip: sent at once, or into the composer
        choosePrompt(prompt) {
            const choice = assist.promptChoice(prompt, S().draft);
            if (choice.send) return assist.send(choice.text);
            S().draft = choice.draft;
            if (assist.auto) assist.auto.pasted(choice.text || choice.draft);
            assist.focusComposer();
            return Promise.resolve(null);
        },
        // the page's record ({entity, id, title}) as the screen context has it
        pageRecord() { const ctx = assist.vm && assist.vm.screenContext; return ctx && ctx.record ? ctx.record : null; },
        // an answer's response actions: the server's list (the builtin download before it answers or when it has no prompts call)
        responseActions() {
            const actions = S().prompts.actions || [{ key: "download", label: assist.labels.download, icon: "sym_o_download", builtin: true }];
            return assist.responseActionsFor(actions, assist.pageRecord());
        },
        // the download, or an app's screen in the shell's quick-create frame (m-qapps-root.openQuickCreate) with the answer's text
        runResponseAction(action, text) {
            if (!action) return;
            if (action.builtin) { if (action.key === "download") assist.downloadMarkdown(text); return; }
            const vm = assist.vm;
            const out = assist.responseActionUrl(action, text, assist.pageRecord(), { linkBase: vm.linkBasePath || "/qapps" });
            if (!out.ok) { console.warn("Assist response action refused: " + out.error, action.url); return; }
            if (out.field) keep("sessionStorage", RESPONSE_TEXT_KEY, JSON.stringify({ field: out.field, text: out.text }));
            if (vm.openQuickCreate) vm.openQuickCreate({ url: out.url, label: action.label });
            if (out.field) assist.responseTextFill();
        },
        // the waiting answer text into the quick-create frame's form, once it has rendered (up to 5 s); then forgotten
        responseTextFill() {
            const started = Date.now();
            const tryIt = () => {
                let waiting = null;
                try { waiting = JSON.parse(kept("sessionStorage", RESPONSE_TEXT_KEY) || "null"); } catch (err) { waiting = null; }
                if (!waiting || !waiting.field) return;
                const doc = root.document;
                const frame = doc && doc.getElementById("m-quick-create-body");
                const target = assist.responseTextTarget(assist.gatherForms(), waiting.field, frame);
                if (target && target.form.vm && target.form.vm.fields) {
                    target.form.vm.fields[waiting.field] = String(waiting.text || "");
                    assist.markField(target.form.el, waiting.field, "ui.fill");
                    keep("sessionStorage", RESPONSE_TEXT_KEY, null);
                    return;
                }
                if (Date.now() - started > 5000) { keep("sessionStorage", RESPONSE_TEXT_KEY, null); return; }
                setTimeout(tryIt, 100);
            };
            tryIt();
        },
        downloadMarkdown(text) {
            const doc = root.document;
            if (!doc || !root.Blob || !root.URL || !root.URL.createObjectURL) return;
            const file = assist.markdownFile(text, S().convo.title);
            moqui.saveBlob(file.fileName, new root.Blob([file.content], { type: file.type }));
        },

        // ---- attachments and dictation ----

        // Keep selections as typed keys. The server resolves them when sending and again on each read.
        addDocument(source, label) {
            if (!source || !source.kind || !assist.featureOn("documents")) return false;
            const trigger = root.document && root.document.activeElement;
            if (trigger && trigger.closest && trigger.closest("[data-ai-opt-out], [data-ai-field]")) return false;
            assist.openDrawer(true);
            S().pane = "chat";
            const max = assist.limits().maxAttachments;
            if (S().attachments.filter((one) => one.status !== "failed").length >= max) {
                S().error = assist.labels.attachTooMany.replace("{n}", max);
                return false;
            }
            const title = [source.kind, label || source.path, source.versionName || source.revision].filter(Boolean).join(" · ");
            S().attachments.push({ key: assist.newId("d-"), fileName: title, status: "ready", document: Object.assign({}, source) });
            return true;
        },
        searchDrive(text) {
            if (!assist.featureOn("documents")) { S().driveSearch = null; return; }
            const key = assist.newId("search-");
            S().driveSearch = { key, text, busy: !!text, files: [] };
            if (!text) return;
            return assist.call("documentFiles", { text }, "POST").then((json) => {
                if (S().driveSearch && S().driveSearch.key === key) Object.assign(S().driveSearch, { busy: false, files: json.files || [] });
            }, (err) => {
                if (S().driveSearch && S().driveSearch.key === key) { S().error = err.errors; S().driveSearch = null; }
            });
        },
        pickDriveDocument(file) {
            S().driveSearch = null;
            return assist.addDocument({ kind: "drive", driveId: file.driveId, path: file.path }, (file.driveName || file.driveId) + " / " + file.path);
        },
        // Only tool result receipts carry links. Text in the answer never supplies a URL.
        documentCitations(row) {
            if (!row || row.kind !== "step" || !row.toolCallId || !row.result || row.isError) return [];
            let data, args, name = row.name;
            try {
                data = JSON.parse(row.result);
                args = typeof row.arguments === "string" ? JSON.parse(row.arguments) : row.arguments;
                if (name === "run_tool") {
                    name = args.name.trim();
                    args = typeof args.parameters === "string" ? JSON.parse(args.parameters) : args.parameters;
                }
            } catch (_) { return []; }
            if (!data || !/^[DF][a-zA-Z0-9_-]{1,80}$/.test(data.documentRef) || !Array.isArray(data.citations) || data.callId !== row.toolCallId) return [];
            if (!["document_read", "document_search"].includes(name) || args?.ref !== data.documentRef) return [];
            return data.citations.filter((c) => c && String(c.cite).startsWith(data.documentRef + ".") && c.at).map((c) => {
                const place = Object.entries(c.at).map(([key, value]) => key + " " + (Array.isArray(value) ?
                    (value[0] === value[1] ? value[0] : value.join("–")) : value)).join(", ");
                return { ref: data.documentRef, cite: c.cite, at: c.at, label: [data.documentRef, place].filter(Boolean).join(" · ") };
            });
        },
        documentUrl(source) {
            if (source.kind === "upload") return assist.attachmentUrl(source.attachmentId);
            const base = assist.vm && assist.vm.linkBasePath;
            if (!base || source.versionName) return null;
            if (source.kind === "drive") return base + "/Commons/Files?drive=" + encodeURIComponent(source.driveId) +
                "&file=" + encodeURIComponent(source.path) + "&path=" + encodeURIComponent(source.path.split("/").slice(0, -1).join("/"));
            if (source.kind === "wiki" || source.kind === "board") return base + "/Commons/Knowledge?wikiPageId=" + encodeURIComponent(source.wikiPageId);
            if (source.kind === "media") return base + "/Media/Videos/VideoDetail?mediaItemId=" + encodeURIComponent(source.mediaItemId);
            return null;
        },
        openDocument(ref, locator) {
            const conversationId = S().convo.conversationId;
            return assist.call("document", { conversationId, ref, preview: true, at: locator || {} }).then((data) => {
                if (conversationId !== S().convo.conversationId) return;
                const url = assist.documentUrl(data.source || {});
                const message = [locator && JSON.stringify(locator), data.preview, data.reasonCode,
                    data.complete === false && assist.labels.partialDocument].filter(Boolean).join("\n");
                const opts = { title: ref + " · " + data.fileName, message, html: false, style: "white-space:pre-wrap;overflow-wrap:anywhere" };
                if (url) Object.assign(opts, { ok: assist.labels.openSource, cancel: true });
                const dialog = assist.vm && assist.vm.$q ? assist.vm.$q.dialog(opts) : root.Quasar.Dialog.create(opts);
                if (url) dialog.onOk(() => root.open(url, "_blank", "noopener"));
                return data;
            }, () => { S().error = assist.labels.sourceChanged; });
        },
        attachmentUrl(attachmentId) { return assist.base() + assist.paths().calls + "/attachment?attachmentId=" + encodeURIComponent(attachmentId); },
        // Files the user attaches (the button, a drop or a paste): each checked against the limits, then uploaded (POST
        // attachments, with the conversation when there is one); a chip each above the composer, with its status.
        addFiles(fileList) {
            if (!assist.featureOn("attachments")) return;
            Array.from(fileList || []).forEach((file) => {
                const problem = assist.attachmentProblem(file, S().attachments, assist.limits());
                if (problem) { S().error = problem.text; return; }
                const key = assist.newId("f-");
                const name = file.name || "file";
                S().attachments.push({ key, name, fileName: name, size: Number(file.size) || 0, mediaType: assist.fileType(file), status: "uploading", attachmentId: null, error: "" });
                const form = new root.FormData();
                form.append("file", file, name);
                if (S().convo.conversationId) form.append("conversationId", S().convo.conversationId);
                assist.upload("attachments", form).then((json) => {
                    const entry = S().attachments.find((one) => one.key === key);
                    if (entry) Object.assign(entry, { status: "ready", attachmentId: String(json.attachmentId), ref: json.ref || null, fileName: json.fileName || name,
                        mediaType: json.mediaType || entry.mediaType, size: Number(json.size) || entry.size, readable: json.readable !== false, image: json.image || null });
                }, (err) => {
                    if (assist.turnOff("attachments", err)) { assist.removeAttachment(key); return; }
                    const entry = S().attachments.find((one) => one.key === key);
                    if (entry) Object.assign(entry, { status: "failed", error: err.errors });
                    S().error = assist.labels.attachFailed.replace("{name}", name) + (err.errors ? ": " + err.errors : "");
                });
            });
        },
        removeAttachment(key) { S().attachments = S().attachments.filter((one) => one.key !== key); },
        // ---- listening for the assistant's name on this device (plans/archive/Machine-Learning.md §2.10): each turn heard is
        // transcribed by this device's model and dropped unless it is addressed to the name (moqui.speech.addressed); the
        // request after the name is sent as a turn, the name alone opens the drawer for the next words, and while listening
        // the answer is read aloud, after which a follow-up needs no name for FOLLOW_MS ----
        // whether this page can listen: this device's own speech to text (the desktop app's shell), never the server's
        listenAvailable() { return !!(moqui.speech && moqui.speech.hear && moqui.speech.transcribeSamples && S().deviceDictation); },
        // the name listened for: the user's name for the assist agent, else "Assist" (the server's name::wake_name)
        wakeName() {
            const agents = (S().bootstrap && S().bootstrap.agents) || [];
            const own = agents.find((agent) => agent.agentId === "assist");
            return (own && own.name) || "Assist";
        },
        toggleListening() { if (S().listen.on) assist.stopListening(); else assist.startListening(); },
        startListening() {
            if (S().listen.on || !assist.listenAvailable()) return Promise.resolve(false);
            Object.assign(S().listen, { on: true, state: "waiting", followUntil: 0 });
            return moqui.speech.hear({ onTurn: (samples) => assist.heardTurn(samples), onSpeech: () => assist.heardSpeech(),
                onProgress: (samples) => assist.heardSoFar(samples), onDrop: () => assist.heardNothing() }).then((hearing) => {
                if (!S().listen.on) { hearing.stop(); return false; }
                assist.hearing = hearing;
                return true;
            }, (err) => {
                Object.assign(S().listen, { on: false, state: "off" });
                S().error = assist.labels.listenFailed;
                console.info("Assist listening: no microphone", err);
                return false;
            });
        },
        stopListening() {
            if (assist.hearing) assist.hearing.stop();
            assist.hearing = null;
            clearTimeout(assist.followTimer);
            Object.assign(S().listen, { on: false, state: "off", followUntil: 0 });
            assist.listenAnswer = null;
        },
        // the follow-up window: the next turn needs no name until it ends
        followUp() {
            S().listen.followUntil = Date.now() + FOLLOW_MS;
            S().listen.state = "following";
            clearTimeout(assist.followTimer);
            assist.followTimer = setTimeout(() => {
                if (S().listen.on && S().listen.state === "following") S().listen.state = "waiting";
            }, FOLLOW_MS);
        },
        // Speech started: a turn of its own (what is heard of it so far is checked for the name); in the follow-up window the
        // next words are the request, so it shows at once.
        heardSpeech() {
            const listen = S().listen;
            assist.turnSeq = (assist.turnSeq || 0) + 1;
            assist.turnNamed = false;
            if (listen.on && listen.state === "following" && Date.now() < listen.followUntil) listen.state = "hearing";
        },
        // What a turn has said so far (a second, two): when it begins with the name, the name shows as heard before the turn
        // ends; the request is still taken from the whole turn, at its end.
        heardSoFar(samples) {
            const listen = S().listen;
            if (!listen.on || listen.state !== "waiting" || assist.turnNamed || assist.soFarBusy || S().dictation.recording) return;
            const seq = assist.turnSeq;
            assist.soFarBusy = true;
            const language = assist.language().split(/[-_]/)[0].toLowerCase() || null;
            return moqui.speech.transcribeSamples(samples, { language }).then((text) => {
                if (seq !== assist.turnSeq || !listen.on || listen.state !== "waiting") return;
                if (moqui.speech.addressed(String(text || "").trim(), assist.wakeName()) === null) return;
                assist.turnNamed = true;
                listen.state = "named";
            }, () => {}).finally(() => { assist.soFarBusy = false; });
        },
        // A turn too short to be one (a cough): what it showed goes back.
        heardNothing() {
            const listen = S().listen;
            if (!listen.on) return;
            if (listen.state === "named") listen.state = "waiting";
            else if (listen.state === "hearing") listen.state = Date.now() < listen.followUntil ? "following" : "waiting";
        },
        // A turn heard: its text on this device, then the request in it, if it is one (else it is dropped, never shown or sent).
        heardTurn(samples) {
            const listen = S().listen;
            if (!listen.on || assist.listenBusy || S().dictation.recording) return;
            assist.listenBusy = true;
            // a turn that started in the follow-up window was in it (its "hearing" state), however long it went on
            const was = listen.state === "hearing" ? "following" : listen.state;
            const followed = listen.state === "hearing" || Date.now() < listen.followUntil;
            listen.state = "transcribing";
            const language = assist.language().split(/[-_]/)[0].toLowerCase() || null;
            return moqui.speech.transcribeSamples(samples, { language }).then((text) => {
                const request = assist.requestOf(text, followed);
                if (request === null) { listen.state = was === "following" && Date.now() < listen.followUntil ? "following" : "waiting"; return; }
                if (!assist.shown()) assist.openDrawer(true);
                if (!request) { assist.followUp(); return; }
                listen.followUntil = 0;
                listen.state = "waiting";
                clearTimeout(assist.followTimer);
                assist.listenAnswer = { askedAt: Date.now() };
                assist.send(request, true, true);
            }, () => { listen.state = was === "following" && Date.now() < listen.followUntil ? "following" : "waiting"; })
                .finally(() => { assist.listenBusy = false; });
        },
        // The request in a turn's text: after the name, or the whole of it in the follow-up window; "" for the name alone,
        // null when it is not for the assistant.
        requestOf(text, following) {
            const heard = String(text || "").trim();
            if (!heard) return null;
            const named = moqui.speech.addressed(heard, assist.wakeName());
            if (named !== null) return named.trim();
            return following ? heard : null;
        },
        // A run ended: while listening, the answer to a request heard is read aloud, then a follow-up may come.
        answered(runId) {
            const asked = assist.listenAnswer;
            if (!asked || !S().listen.on) return;
            assist.listenAnswer = null;
            const rows = assist.threadRows(S().convo).filter((row) => row.kind === "text" && row.runId === runId && row.text);
            const text = assist.speakableText(rows.map((row) => row.text).join("\n\n"));
            if (!text || !moqui.speech || !moqui.speech.speak) { assist.followUp(); return; }
            S().listen.state = "speaking";
            const reading = moqui.speech.speak(text, { language: assist.language() || undefined, held: assist.besidePrivate() });
            reading.done.catch((err) => console.info("Assist listening: the answer was not read", err))
                .finally(() => { if (S().listen.on) assist.followUp(); });
        },
        // how this browser dictates now (dictationMode with what it has); a transcribe the server refused is off, and so is all
        // dictation on a screen opted out of AI (data-ai-opt-out="screen", design-people PE-21)
        dictationNow() {
            if (assist.pageAiOff(root.document)) return null;
            const features = S().available ? assist.features() : {};
            const nav = root.navigator;
            // whether this device has its own speech to text model (moqui.speech, the apps' shell): asked here first, again as
            // the drawer opens and at each Dictate (checkDeviceDictation)
            if (S().deviceDictation === undefined) assist.checkDeviceDictation();
            // the browser's recognizer sends the audio to its vendor, which a private conversation does not
            return assist.dictationMode(Object.assign({}, features, { transcribe: features.transcribe && !S().off.transcribe,
                browserDictation: features.browserDictation && !assist.besidePrivate() }),
                { mediaRecorder: !!(root.MediaRecorder && nav && nav.mediaDevices && nav.mediaDevices.getUserMedia), speech: !!(root.SpeechRecognition || root.webkitSpeechRecognition),
                    device: !!S().deviceDictation });
        },
        // what a call beside a private conversation says of it, else null (js/WebrootAssistPrivate.js)
        besidePrivate() { return assist.privacy ? assist.privacy.beside() : null; },
        // the page's language ("en"), for transcribe and the browser's recognizer
        language() {
            const doc = root.document;
            return String((doc && doc.documentElement && doc.documentElement.lang) || (root.navigator && root.navigator.language) || "");
        },
        // Ask the device again whether it has a speech to text model (a download in the shell, or a removal, since the last
        // ask), at most every DEVICE_RECHECK_MS: the answer is S().deviceDictation, false until it comes and without the app.
        checkDeviceDictation() {
            const speech = moqui.speech;
            if (S().deviceDictation === undefined) S().deviceDictation = false;
            if (!speech || !speech.onDevice || !speech.onDevice()) return Promise.resolve(false);
            const now = Date.now();
            if (assist.deviceCheckedAt && now - assist.deviceCheckedAt < DEVICE_RECHECK_MS) return Promise.resolve(S().deviceDictation);
            assist.deviceCheckedAt = now;
            return Promise.resolve(speech.models(true)).then(() => speech.how("transcribe"))
                .then((way) => { S().deviceDictation = way === "device"; return S().deviceDictation; }, () => S().deviceDictation);
        },
        toggleDictation() {
            if (S().dictation.recording) { assist.stopDictation(); return; }
            assist.checkDeviceDictation();
            const mode = assist.dictationNow();
            if (mode === "transcribe" || mode === "device") assist.record(mode);
            else if (mode === "browser") assist.listen();
        },
        // the microphone recorded until Stop (or maxAudioBytes), then POST transcribe (or this device's model); the text goes
        // into the draft
        record(mode) {
            const dictation = S().dictation;
            const max = assist.limits().maxAudioBytes;
            root.navigator.mediaDevices.getUserMedia({ audio: true }).then((stream) => {
                const recorder = new root.MediaRecorder(stream);
                // the device's model takes at most moqui.speech.maxDictationMs: the recording stops there and is transcribed
                const longest = mode === "device" ? Number(moqui.speech && moqui.speech.maxDictationMs) || 0 : 0;
                const timer = longest ? root.setTimeout(() => { if (recorder.state !== "inactive") recorder.stop(); }, longest) : null;
                const chunks = [];
                let bytes = 0;
                recorder.ondataavailable = (event) => {
                    if (!event.data || !event.data.size) return;
                    // the chunk past the limit is not kept: what was said before it is transcribed
                    if (bytes + event.data.size > max) { if (recorder.state !== "inactive") recorder.stop(); return; }
                    chunks.push(event.data);
                    bytes += event.data.size;
                };
                recorder.onstop = () => {
                    if (timer) root.clearTimeout(timer);
                    stream.getTracks().forEach((track) => track.stop());
                    dictation.recording = false;
                    assist.recorder = null;
                    const type = String(recorder.mimeType || "audio/webm").split(";")[0];
                    if (!chunks.length) return;
                    if (mode === "device") assist.transcribeOnDevice(new root.Blob(chunks, { type }));
                    else assist.transcribe(new root.Blob(chunks, { type }), type);
                };
                assist.recorder = recorder;
                dictation.recording = true;
                recorder.start(1000);
            }, (err) => { S().error = assist.labels.dictationFailed; console.info("Assist dictation: no microphone", err); });
        },
        transcribe(recorded, recordedType) {
            const dictation = S().dictation;
            dictation.busy = true;
            // sent as a 16 kHz WAV made in the page where it has moqui.speech (the built-in engine reads no browser's
            // recording as it is), and not sent when silent
            const prepared = moqui.speech && moqui.speech.prepare ? moqui.speech.prepare(recorded, assist.limits().maxAudioBytes) : Promise.resolve(recorded);
            return prepared.then((blob) => assist.sendDictation(blob, blob.type || recordedType), (err) => {
                dictation.busy = false;
                S().error = assist.labels.dictationFailed + (err && err.message ? ": " + err.message : "");
            });
        },
        // a recording posted to transcribe: its text into the draft
        sendDictation(blob, type) {
            const dictation = S().dictation;
            const form = new root.FormData();
            const ext = /ogg/.test(type) ? "ogg" : /mp4/.test(type) ? "m4a" : /wav/.test(type) ? "wav" : /mpeg/.test(type) ? "mp3" : "webm";
            form.append("audio", blob, "dictation." + ext);
            const language = assist.language().split(/[-_]/)[0].toLowerCase();
            if (language) form.append("language", language);
            const beside = assist.besidePrivate();
            Object.keys(beside || {}).forEach((name) => form.append(name, String(beside[name])));
            return assist.upload("transcribe", form).then((json) => {
                dictation.busy = false;
                S().draft = assist.insertDictation(S().draft, json.text);
                assist.focusComposer();
            }, (err) => {
                dictation.busy = false;
                if (!assist.turnOff("transcribe", err)) S().error = assist.labels.dictationFailed + (err.errors ? ": " + err.errors : "");
            });
        },
        // a recording's text by this device's own model (moqui.speech); one that fails turns the device off for the drawer, so
        // the next dictation goes to the server, until the device is asked again (checkDeviceDictation)
        transcribeOnDevice(blob) {
            const dictation = S().dictation;
            dictation.busy = true;
            const language = assist.language().split(/[-_]/)[0].toLowerCase();
            return moqui.speech.transcribe(blob, { language: language || null }).then((heard) => {
                dictation.busy = false;
                S().draft = assist.insertDictation(S().draft, heard.text);
                assist.focusComposer();
            }, (err) => {
                dictation.busy = false;
                S().deviceDictation = false;
                S().error = assist.labels.dictationFailed + (err && err.message ? ": " + err.message : "");
            });
        },
        // the browser's speech API (sends the audio to the browser's vendor; only when the admin allows it)
        listen() {
            const Recognition = root.SpeechRecognition || root.webkitSpeechRecognition;
            const dictation = S().dictation;
            const recognition = new Recognition();
            recognition.lang = assist.language();
            recognition.interimResults = false;
            recognition.continuous = true;
            recognition.onresult = (event) => {
                for (let i = event.resultIndex; i < event.results.length; i++) {
                    if (event.results[i].isFinal) S().draft = assist.insertDictation(S().draft, event.results[i][0].transcript);
                }
            };
            recognition.onerror = (event) => { S().error = assist.labels.dictationFailed + (event && event.error ? ": " + event.error : ""); };
            recognition.onend = () => { dictation.recording = false; assist.recognition = null; };
            assist.recognition = recognition;
            dictation.recording = true;
            try { recognition.start(); } catch (err) { dictation.recording = false; assist.recognition = null; S().error = assist.labels.dictationFailed; }
        },
        stopDictation() {
            if (assist.recorder && assist.recorder.state !== "inactive") assist.recorder.stop();
            if (assist.recognition) assist.recognition.stop();
        },

        // ---- queued messages, text actions ----

        // a queued message's Edit (op edit, text) or Cancel; one the run folded in already (409) reads the conversation again
        changeQueued(inputId, op, text) {
            const convo = S().convo;
            return assist.busy("queued:" + inputId, assist.call("queued", assist.auto ? assist.auto.toEdit(assist.queuedParams(inputId, op, text)) : assist.queuedParams(inputId, op, text), "POST").then((json) => {
                assist.queuedAnswered(convo, inputId, json);
                return json;
            }, (err) => {
                if (assist.turnOff("queued", err) && err.status === 501) return null;
                if (err.status === 409 || err.status === 404) assist.refresh(); else S().error = err.errors;
                return null;
            }));
        },
        // POST textAction (m-rich-text's toolbar): resolves to {action, text, original}; rejects with {errors}
        runTextAction(action, text, options) {
            const opts = options || {};
            const built = assist.textActionParams(action, text, { maxChars: assist.limits().maxTextActionChars, language: opts.language, field: opts.field });
            if (!built.ok) return Promise.reject({ status: 0, errors: built.error });
            return assist.call("textAction", Object.assign(built.params, assist.besidePrivate()), "POST").catch((err) => { assist.turnOff("textActions", err); throw err; });
        },

        // ---- memory and skills (the Memory and My skills panes, Save as skill) ----

        // the memory gates now: the conversation's, else the user's preference from bootstrap
        memoryGate() { return S().convo.memory || assist.memoryOf(S().bootstrap && S().bootstrap.memory); },
        loadMemory() {
            const pane = S().memoryPane;
            pane.loading = true;
            pane.error = "";
            return assist.call("memories", { conversationId: S().convo.conversationId }).then((json) => {
                pane.loading = false;
                pane.memories = Array.isArray(json.memories) ? json.memories : [];
                pane.lessons = Array.isArray(json.lessons) ? json.lessons : [];
                if (json.memory) assist.takeMemory(json.memory);
            }, (err) => {
                pane.loading = false;
                if (assist.turnOff("memory", err)) { if (S().pane === "memory") S().pane = "chat"; } else pane.error = err.errors;
            });
        },
        takeMemory(memory) {
            const gate = assist.memoryOf(memory);
            if (S().convo.conversationId) S().convo.memory = gate;
            if (S().bootstrap) S().bootstrap.memory = Object.assign({}, S().bootstrap.memory, { preference: gate.preference });
        },
        // POST memory; resolves to its answer, or null when refused (the pane shows why)
        memoryCall(params) {
            S().memoryPane.error = "";
            return assist.busy("memory", assist.call("memory", params, "POST").then((json) => {
                if (json.memory && json.memory.preference !== undefined) assist.takeMemory(json.memory);
                return json;
            }, (err) => { S().memoryPane.error = err.errors; S().error = err.errors; return null; }));
        },
        // the gate: create on or off, for always (the preference) or for this conversation (null clears its override)
        setMemory(create, scope) { return assist.memoryCall(assist.memorySettingParams(create, scope, S().convo.conversationId)); },
        // the Settings dialog (GET settings for the conversation's agent); a server without it takes the item away
        openSettings() {
            S().settings.open = true;
            S().settings.error = "";
            S().settings.nameError = "";
            S().settings.turnsError = "";
            return assist.loadSettings();
        },
        // GET settings: only the newest read is taken, and none while a change is in flight (its answer or a read after
        // it says what the server has); a server without the call, or with the agents off, takes the item away
        loadSettings() {
            const settings = S().settings;
            const seq = ++settings.seq;
            settings.loading = true;
            return assist.call("settings", { agentId: S().convo.agentId || S().agentId }).then((json) => {
                if (seq !== settings.seq || settings.posting > 0) return null;
                settings.loading = false;
                settings.data = json;
                return json;
            }, (err) => {
                if (seq !== settings.seq) return null;
                settings.loading = false;
                if (err.status === 501 || (err.json && err.json.code === "disabled")) {
                    S().off = Object.assign({}, S().off, { settings: true });
                    settings.open = false;
                } else settings.error = err.errors;
                return null;
            });
        },
        // turn rows of a list on or off: shown at once, posted (at most SETTINGS_MAX_IDS a call), and put back with the
        // reason when the server refuses. A change's answer is taken when it was the only one in flight; after changes at
        // once, the lists are read again when the last is answered, so an answer that came out of order is never shown.
        setSettings(list, ids, on) {
            const settings = S().settings;
            if (!settings.data || !ids || !ids.length) return Promise.resolve(false);
            const chunks = assist.settingsChunks(ids, assist.SETTINGS_MAX_IDS);
            if (chunks.length > 1) return Promise.all(chunks.map((chunk) => assist.setSettings(list, chunk, on))).then((done) => done.every(Boolean));
            const params = assist.settingsParams(list, ids, on, settings.data.agentId);
            if (!params) return Promise.resolve(false);
            const before = assist.settingsMark(settings.data, list, ids, on);
            settings.error = "";
            settings.seq++;
            settings.posting++;
            if (settings.posting > 1) settings.raced = true;
            const settled = () => {
                settings.posting--;
                if (settings.posting > 0 || !settings.raced) return false;
                settings.raced = false;
                assist.loadSettings();
                return true;
            };
            return assist.busy("settings", assist.call("settings", params, "POST").then((json) => {
                if (!settled() && settings.posting === 0) settings.data = json;
                return true;
            }, (err) => {
                assist.settingsRestore(settings.data, list, before);
                settings.error = assist.labels.settingsFailed + (err.errors ? ": " + err.errors : "");
                settled();
                return false;
            }));
        },
        // the General tab: the user's name for Assist (POST settings kind=name, which checks it; empty clears it). The answer
        // names the assist agent at once; a refusal is the field's error.
        setName(value) {
            const settings = S().settings;
            settings.nameError = "";
            const params = { kind: "name", value: String(value || "").trim(), agentId: settings.data ? settings.data.agentId : S().agentId };
            return assist.busy("settings", assist.call("settings", params, "POST").then((json) => {
                settings.data = json;
                assist.applyName(json.general && json.general.name);
                return true;
            }, (err) => { settings.nameError = err.errors; return false; }));
        },
        // the General tab: Turns allowed (POST settings kind=turns; empty goes back to the agent's). The bootstrap's maxSteps
        // follows it.
        setTurns(value) {
            const settings = S().settings;
            settings.turnsError = "";
            const params = { kind: "turns", value: value ? String(value) : "", agentId: settings.data ? settings.data.agentId : S().agentId };
            return assist.busy("settings", assist.call("settings", params, "POST").then((json) => {
                settings.data = json;
                const turns = json.general && json.general.turns;
                const limits = S().bootstrap && S().bootstrap.limits;
                if (turns && limits) limits.maxSteps = turns.value || turns.default;
                return true;
            }, (err) => { settings.turnsError = err.errors; return false; }));
        },
        // the General tab: how Assist sees screens (POST settings kind=screens: text, page or auto)
        setScreens(value) {
            const settings = S().settings;
            settings.screensError = "";
            const params = { kind: "screens", value: String(value || ""), agentId: settings.data ? settings.data.agentId : S().agentId };
            return assist.busy("settings", assist.call("settings", params, "POST").then((json) => { settings.data = json; return true; }, (err) => { settings.screensError = err.errors; return false; }));
        },
        // the settings answer's name ({value, default}) as the assist agent's in the bootstrap
        applyName(name) {
            const boot = S().bootstrap;
            if (!boot || !Array.isArray(boot.agents) || !name) return;
            boot.agents = boot.agents.map((agent) => (agent.agentId === "assist" ? Object.assign({}, agent, { name: name.value || name.default }) : agent));
        },
        // the General tab: memory (the user's preference) and other sites in canvases (ASSIST_CANVAS_EXTERNAL)
        setCanvasExternal(on) {
            const boot = S().bootstrap;
            if (boot && boot.features) boot.features.canvasExternal = !!on;
            const general = S().settings.data && S().settings.data.general;
            if (general) general.canvasExternal = !!on;
            const vm = assist.vm;
            if (vm && vm.setPreference && vm.userId) vm.setPreference("ASSIST_CANVAS_EXTERNAL", on ? "true" : "false");
        },
        memoryOp(op, input) {
            const params = assist.memoryParams(op, input);
            if (!params) return Promise.resolve(false);
            return assist.memoryCall(params).then((json) => { if (json) assist.loadMemory(); return !!json; });
        },
        loadSkills() {
            const pane = S().skillsPane;
            pane.loading = true;
            pane.error = "";
            return assist.call("skills").then((json) => {
                pane.loading = false;
                pane.list = Array.isArray(json.skills) ? json.skills : [];
            }, (err) => {
                pane.loading = false;
                if (assist.turnOff("skills", err)) { if (S().pane === "skills") S().pane = "chat"; } else pane.error = err.errors;
            });
        },
        // the skill editor (the drawer's skill pane) on a skill of the user's, or on a draft from a completed run
        editSkill(editor) {
            S().skillEditor = Object.assign({ token: assist.newId("s-"), markdown: "", skillId: null, title: "", learned: false, runId: null, loading: true, saving: false,
                errors: "", saved: null, back: S().pane === "skills" ? "skills" : "chat" }, editor);
            S().pane = "skill";
            return S().skillEditor;
        },
        openSkill(skill) {
            const token = assist.editSkill({ skillId: String(skill.skillId), title: skill.title || skill.name || "" }).token;
            return assist.call("skills", { skillId: skill.skillId }).then((json) => {
                const editor = S().skillEditor;
                if (!editor || editor.token !== token) return;
                editor.loading = false;
                editor.markdown = String((json.skill && json.skill.markdown) || "");
            }, (err) => { const editor = S().skillEditor; if (editor && editor.token === token) { editor.loading = false; editor.errors = err.errors; } });
        },
        // Save as skill on a completed run: POST skill op=draft, the procedure drafted from the run's calls, to edit then save
        draftSkill(runId) {
            const token = assist.editSkill({ runId: String(runId), learned: true }).token;
            return assist.call("skill", { op: "draft", runId }, "POST").then((json) => {
                const editor = S().skillEditor;
                if (!editor || editor.token !== token) return;
                editor.loading = false;
                editor.markdown = String(json.markdown || "");
            }, (err) => {
                const editor = S().skillEditor;
                if (assist.turnOff("saveSkill", err)) { S().skillEditor = null; S().pane = "chat"; return; }
                if (editor && editor.token === token) { editor.loading = false; editor.errors = err.errors; }
            });
        },
        // POST skill op=save; the server's front matter problems shown in the editor
        saveSkill() {
            const editor = S().skillEditor;
            if (!editor) return Promise.resolve(null);
            editor.saving = true;
            editor.errors = "";
            editor.saved = null;
            return assist.call("skill", { op: "save", markdown: editor.markdown, skillId: editor.skillId, learned: editor.learned ? true : null }, "POST").then((json) => {
                editor.saving = false;
                editor.saved = json;
                if (json.skillId) editor.skillId = String(json.skillId);
                if (S().skillsPane.list.length) assist.loadSkills();
                return json;
            }, (err) => { editor.saving = false; editor.errors = err.errors; return null; });
        },
        // a skill's retire or share (a site copy for an admin's review)
        skillOp(op, skill) {
            return assist.busy("skill:" + skill.skillId, assist.call("skill", { op, skillId: skill.skillId }, "POST").then(() => assist.loadSkills(),
                (err) => { S().skillsPane.error = err.errors; }));
        }
    });

    // ---- the components (registered by WebrootVue.qvt.js, or late) ----

    const components = {};
    const st = () => assist.state;

    // The header button: opens the drawer; the badge is what waits for the user (tasks.counts.waiting).
    components["m-assist-button"] = {
        name: "mAssistButton",
        // open: the drawer open or the float shown, whichever form is current
        computed: { labels() { return labelsOf(this); }, count() { return st().taskCount; }, open() { return assist.shown(); },
            listening() { return st().listen.on; }, listenTitle() { return this.labels.listeningFor.replace("{name}", assist.wakeName()); } },
        methods: { toggle() { assist.toggle(false); } },
        template:
            '<q-btn flat round dense id="m-assist-button" icon="sym_o_auto_awesome" :class="{\'text-primary\': open}" :aria-label="labels.assist" :aria-expanded="open ? \'true\' : \'false\'" @click="toggle">' +
                '<q-badge v-if="count" floating rounded color="negative" data-assist-badge>{{count > 99 ? \'99+\' : count}}</q-badge>' +
                '<q-badge v-else-if="listening" floating rounded color="positive" data-assist-listening :aria-label="listenTitle"><q-icon name="sym_o_hearing" size="10px"></q-icon></q-badge>' +
                '<q-tooltip>{{labels.assist}} ({{$root.paletteKeyHint ? $root.paletteKeyHint.replace(\'K\', \'J\') : \'Ctrl J\'}})</q-tooltip>' +
            '</q-btn>'
    };

    // The drawer: one right q-drawer in the shell's layout, mounted on first open and kept, persistent (an overlay q-drawer would hide on every navigation and on Esc; the drawer closes by its own Close, Mod+J and a second Esc). Docked 420 px (320–720 by the handle,
    // kept as ASSIST_WIDTH), the full width below 600 px; it pushes the page from 1440 px and overlays it below.
    // Undocked (plans/archive/Terminal-Fancy.md §10.5, D17) the drawer is shut and its body is in a float: the teleport
    // targets the float's body while there is one (moqui.floats.target, only once that body is mounted) and is off
    // while docked, so the body is the same instance in both places and keeps its run, its draft and its panes. Shut,
    // the drawer pushes nothing.
    components["m-shell-assist"] = {
        name: "mShellAssist",
        computed: {
            s() { return st(); },
            open: { get() { return st().open; }, set(value) { if (value) assist.openDrawer(); else assist.closeDrawer(); } },
            phone() { return this.$q.screen.width < 600; },
            width() { return this.phone ? this.$q.screen.width : assist.drawerWidth(); },
            // a canvas takes the page beside the drawer, so the drawer pushes it rather than covering its right side
            overlay() { return this.$q.screen.width < 1440 && !(this.$q.screen.width >= 600 && assist.canvasShown()); },
            // the float's body while Assist floats, else null (the teleport is off: the body is in the drawer)
            floatTarget() { return moqui.floats ? moqui.floats.target("assist", "") : null; },
            labels() { return labelsOf(this); },
            // the folded drawer's bar (the View page pill): the hand-off it waits on, and the status it shows
            handoff() { return st().folded ? assist.watchingHandoff() : null; },
            pillText() { return this.handoff ? this.labels.handoff : (assist.statusOf(st().convo) || this.labels.assist); }
        },
        data() { return { confirmReturn: false }; },
        methods: {
            unfold() { this.confirmReturn = false; assist.unfold(); },
            returnIt() {
                const handoff = this.handoff;
                if (!handoff) return;
                if (!this.confirmReturn && assist.handoffEdited(handoff, assist.gatherForms())) { this.confirmReturn = true; return; }
                this.confirmReturn = false;
                assist.returnHandoff(handoff);
            },
            skipIt() { this.confirmReturn = false; if (this.handoff) assist.abandonHandoff(this.handoff, "skipped"); }
        },
        template:
            '<q-drawer v-model="open" side="right" bordered persistent :width="width" :breakpoint="0" :overlay="overlay" class="m-assist" id="m-assist-drawer" data-assist-drawer>' +
                '<teleport :to="floatTarget || \'body\'" :disabled="!floatTarget">' +
                    '<m-assist-body v-if="s.mounted" :floated="!!floatTarget"></m-assist-body>' +
                '</teleport>' +
            '</q-drawer>' +
            '<div v-if="s.folded && phone" id="m-assist-pill" class="m-assist-pill row items-center no-wrap q-pa-xs shadow-4 rounded-borders" data-assist-self role="status"' +
                ' :class="$q.dark.isActive ? \'bg-grey-10\' : \'bg-white\'" style="position: fixed; left: 8px; right: 8px; bottom: calc(8px + var(--m-foot, 0px)); z-index: 3000" @click="unfold">' +
                '<template v-if="s.folded === \'canvas\'"><q-btn-toggle :model-value="\'canvas\'" dense unelevated no-caps class="col" toggle-color="primary" spread data-assist-canvas-tabs' +
                    ' :options="[{label: labels.chat, value: \'chat\', attrs: {\'data-assist-tab\': \'chat\'}}, {label: labels.canvas, value: \'canvas\', attrs: {\'data-assist-tab\': \'canvas\'}}]"' +
                    ' @update:model-value="(tab) => tab === \'chat\' && unfold()" @click.stop></q-btn-toggle></template>' +
                '<template v-else><q-icon name="sym_o_auto_awesome" color="primary" size="sm" class="q-mx-xs"></q-icon>' +
                '<div class="col text-caption" data-assist-pill-status><div class="ellipsis">{{pillText}}</div><div v-if="confirmReturn" class="text-warning">{{labels.returnEdited}}</div></div>' +
                '<template v-if="handoff"><q-btn dense flat no-caps color="primary" :label="confirmReturn ? labels.saveAnyway : labels.letAssistSave" :loading="handoff.status === \'returning\'" data-assist-pill-action="return" @click.stop="returnIt"></q-btn>' +
                    '<q-btn dense flat no-caps :label="labels.skip" :loading="handoff.status === \'abandoning\'" data-assist-pill-action="skip" @click.stop="skipIt"></q-btn></template>' +
                '<q-btn dense flat round icon="sym_o_expand_less" :aria-label="labels.open" data-assist-pill-action="open" @click.stop="unfold"></q-btn></template>' +
            '</div>'
    };

    // What is in the drawer, docked or floated (§10.5): the header, the panes, the thread, the cards and the composer. The root
    // element carries data-assist-self, which keeps Assist out of its own content wherever the body is (§10.7). The width
    // handle is the drawer's alone; a float is sized by its frame.
    components["m-assist-body"] = {
        name: "mAssistBody",
        props: { floated: { type: Boolean, default: false } },
        data() { return { escArmed: false, width: 0 }; },
        computed: {
            labels() { return labelsOf(this); },
            s() { return st(); },
            convo() { return st().convo; },
            // what the header has no room for beside the agent's name is in its menu
            narrow() { return this.width > 0 && this.width < 480; },
            // the lock of a private conversation (js/WebrootAssistPrivate.js)
            privateOn() { return !!assist.privacy; },
            slim() { return this.width > 0 && this.width < 400; },
            actionsInMenu() { return this.narrow || this.pageActions.length > 1; },
            phone() { return this.$q.screen.width < 600; },
            // Undock is offered where something may float (not below 600 px nor on a handheld screen)
            canFloat() { return !!(moqui.floats && moqui.floats.canFloat()); },
            boot() { return st().bootstrap || {}; },
            agents() { return this.boot.agents || []; },
            agent() { return this.agents.find((agent) => agent.agentId === (this.convo.agentId || st().agentId)) || assist.firstAgent(this.agents) || {}; },
            tiers() { return this.agent.tierFixed ? [] : (this.agent.tiers && this.agent.tiers.length ? this.agent.tiers : this.boot.tiers || []); },
            tierOptions() { return this.tiers.map((tier) => ({ label: tier.charAt(0).toUpperCase() + tier.slice(1), value: tier })); },
            // one reached by its name only is listed while it is the current one
            agentOptions() { return this.agents.filter((agent) => agent.listed !== false || agent.agentId === this.agent.agentId).map((agent) => ({ label: agent.name || agent.agentId, value: agent.agentId })); },
            // the page actions of the apps (page-action) whose agent this user has
            pageActions() { const ids = this.agents.map((agent) => agent.agentId); return (st().prompts.pageActions || []).filter((action) => action.screen || ids.indexOf(action.agent) >= 0); },
            paused() { const run = this.convo.activeRunId ? this.convo.runs[this.convo.activeRunId] : null; return assist.waitsForUser(run); },
            elsewhere() { const follow = this.convo.follow; return !!(this.convo.conversationId && follow.clientId && follow.clientId !== assist.clientId); },
            approvals() { return Object.keys(this.convo.approvals).map((key) => this.convo.approvals[key]); },
            // the status line goes to the approval the run waits on (issue 206)
            toApproval() { return (this.paused && this.approvals.some((card) => card.status === "pending")) || (!!assist.workers && !this.convo.openedFrom && assist.workers.asksUser(this.convo)); },
            questions() { return Object.keys(this.convo.questions).map((key) => this.convo.questions[key]).filter((card) => (card.status === "open" || card.local) && !this.ofWorker(card)); },
            handoffs() { return Object.keys(this.convo.handoffs).map((key) => this.convo.handoffs[key]).filter((card) => (card.status === "watching" || card.status === "failed" || card.status === "abandoning") && !this.ofWorker(card)); },
            canvasHidden() { return !!(this.convo.canvas && !this.convo.canvas.closed && this.convo.canvas.hidden); },
            // a canvas the phone's tabs switch to: one there and not closed
            canvasView() { return !!(assist.canvasView(this.convo) && !(this.convo.canvas && this.convo.canvas.closed)); },
            meter() { return assist.contextMeter(this.convo.context); },
            memoryOn() { return assist.featureOn("memory"); },
            skillsOn() { return assist.featureOn("saveSkill") && !st().off.skills; },
            // the Constitution / Rules pane and the reference dialog of the chat's links (js/WebrootConstitution.js)
            constitutionOn() { return !!moqui.constitution; },
            constitutionDialog() { return moqui.constitution ? moqui.constitution.chatDialog() : null; },
            memoryGate() { return assist.memoryGate(); },
            // the page, its record and the agent: the suggested prompts follow them
            promptKey() {
                const record = this.$root.screenRecord;
                return (this.$root.currentPath || "") + "|" + (record ? record.entity + ":" + record.id : "") + "|" + (this.convo.agentId || st().agentId || "");
            }
        },
        watch: {
            promptKey() { assist.schedulePrompts(); },
            // moved between the drawer and the float: an element moved loses its scroll, so the thread is put back where it was
            // (taken before the move, as the move itself may report a scroll of 0)
            floated() {
                const kept = assist.threadScroll ? Object.assign({}, assist.threadScroll) : null;
                this.$nextTick(() => { if (this.$refs.thread && this.$refs.thread.restoreScroll) this.$refs.thread.restoreScroll(kept); });
            }
        },
        mounted() {
            const el = this.$el;
            if (!root.ResizeObserver || !el || el.nodeType !== 1) return;
            this.sizes = new root.ResizeObserver(() => { this.width = el.clientWidth; });
            this.sizes.observe(el);
        },
        beforeUnmount() { if (this.sizes) this.sizes.disconnect(); },
        methods: {
            showCanvas() { assist.showCanvas(); },
            // ask the next run to summarize the earlier messages, or take the request back (POST summarize)
            summarize(wanted) {
                const convo = this.convo;
                if (!convo.conversationId) return;
                assist.call("summarize", { conversationId: convo.conversationId, summarize: wanted }, "POST")
                    .then((json) => { convo.summarizeNext = !!json.summarizeNext; }, (err) => { st().error = err.errors; });
            },
            // a worker's question or hand-off is on its card in the thread
            ofWorker(card) { return !!assist.workers && assist.workers.isWorkers(this.convo, card); },
            showApproval() { if (this.toApproval && this.$refs.thread) { if (!this.$refs.thread.firstApproval()) this.$refs.thread.firstWorker(); } },
            setTier(tier) { st().tier = tier; if (assist.auto) assist.auto.tierPicked(); },
            setAgent(agentId) { if (agentId !== st().agentId) { st().agentId = agentId; assist.newConversation(); } },
            // a page action: its agent in a new conversation on this page, with its suggested prompts
            runPageAction(action) {
                if (action.screen) {
                    // a screen of the app opened with this page as its parameter (the screen builder on this page)
                    const base = this.$root.linkBasePath || "/qapps";
                    root.location.href = base + "/" + String(action.screen).replace(/^\//, "") + "?page=" + encodeURIComponent(root.location.pathname + root.location.search);
                    return;
                }
                assist.openAt(action.agent);
            },
            newConversation() { assist.newConversation(); },
            pane(name) {
                st().pane = st().pane === name ? "chat" : name;
                if (st().pane === "history") assist.loadHistory();
                if (st().pane === "tasks") assist.refreshTasks();
                if (st().pane === "skills") assist.loadSkills();
            },
            // the header menu's quick gate: the user's preference (always); the Memory pane also sets it for this conversation only
            setRemember(on) { assist.setMemory(on, "always"); },
            followHere() { assist.followHere(); },
            toggleFollow(on) { assist.setFollowOn(on); },
            openSettings() { assist.openSettings(); },
            // the header's Close: the drawer closes; floated, it is the float's Close (back to the drawer, shut)
            close() { assist.close(); },
            undock() { assist.undock(false); },
            showChip(chip) {
                if (chip.kind !== "navigate") return;
                assist.hideCanvas();
                const checked = assist.safePath(chip.path, chip.parameters, { linkBase: this.$root.linkBasePath || "/qapps" });
                if (checked.ok) this.$root.setUrl(checked.url);
            },
            // Esc returns focus to the page; a second Esc closes the drawer, or hides the float (in both forms: Esc is the content's).
            // Beside a page's dialog (issue 206) Esc gives the keys back to the dialog and does not close it: Quasar closes its top
            // dialog on an Esc that reaches the window, so neither the keydown nor its keyup goes further.
            onKey(event) {
                if (event.key !== "Escape" || event.defaultPrevented) return;
                if (root.document.querySelector(".q-menu")) return;
                if (st().pageModals > 0 && assist.beside()) {
                    event.stopPropagation();
                    this.escHeld = true;
                    assist.focusPageDialog();
                    return;
                }
                if (root.document.querySelector(".q-dialog")) return;
                event.stopPropagation();
                if (this.escArmed) { this.escArmed = false; assist.hide(); return; }
                this.escArmed = true;
                const active = root.document.activeElement;
                if (active && active.blur) active.blur();
                const canvas = root.document.getElementById("m-canvas");
                if (canvas && canvas.focus) { canvas.setAttribute("tabindex", "-1"); canvas.focus(); }
                setTimeout(() => { this.escArmed = false; }, 1500);
            },
            onKeyUp(event) {
                if (event.key !== "Escape" || !this.escHeld) return;
                this.escHeld = false;
                event.stopPropagation();
            },
            canvasTab() { if (this.canvasHidden) assist.showCanvas(); assist.canvasTab(); },
            startResize(event) {
                event.preventDefault();
                const startX = event.clientX;
                const wide = assist.canvasShown();
                const startWidth = assist.drawerWidth();
                const move = (e) => assist.setWidth(startWidth + (startX - e.clientX), wide);
                const up = () => { root.document.removeEventListener("mousemove", move); root.document.removeEventListener("mouseup", up); };
                root.document.addEventListener("mousemove", move);
                root.document.addEventListener("mouseup", up);
            }
        },
        template:
                '<div class="m-assist-body column no-wrap fit" :class="{\'m-assist-floated\': floated}" data-assist-self="assist" @keydown="onKey" @keyup="onKeyUp">' +
                    '<div v-if="!phone && !floated" class="m-assist-resize" @mousedown="startResize" aria-hidden="true"></div>' +
                    '<div class="row items-center no-wrap q-px-sm q-py-xs m-assist-header">' +
                        '<q-icon name="sym_o_auto_awesome" size="sm" class="q-mr-xs text-primary"></q-icon>' +
                        '<div v-if="convo.openedFrom" class="text-subtitle2 text-weight-medium ellipsis">{{convo.openedFrom.taskTitle || labels.workers}}</div>' +
                        '<q-select v-else-if="agentOptions.length > 1" :model-value="convo.agentId || s.agentId" @update:model-value="setAgent" :options="agentOptions" emit-value map-options dense borderless options-dense class="m-assist-agent" for="m-assist-agent" :aria-label="labels.agent"></q-select>' +
                        '<div v-else class="text-subtitle2 text-weight-medium ellipsis">{{agent.name || labels.assist}}</div>' +
                        '<q-space></q-space>' +
                        '<q-select v-if="tierOptions.length > 1 && !convo.openedFrom" :model-value="s.tier || tiers[0]" @update:model-value="setTier" :options="tierOptions" emit-value map-options dense borderless options-dense class="m-assist-tier" id="m-assist-tier" :aria-label="labels.tier"><q-tooltip>{{labels.tier}}</q-tooltip></q-select>' +
                        '<div v-if="meter" class="m-assist-context q-mx-xs cursor-pointer" id="m-assist-context" tabindex="0" role="button" :data-assist-context-level="meter.level" :data-percent="meter.percent" :aria-label="meter.tooltip">' +
                            '<q-circular-progress :value="meter.value" size="24px" :thickness="0.2" :color="meter.level === \'warning\' ? \'warning\' : \'primary\'" track-color="grey-5" show-value font-size="8px">{{meter.percent}}</q-circular-progress>' +
                            '<q-tooltip>{{meter.tooltip}}</q-tooltip>' +
                            // the earlier messages summarized by the next run, whatever the watermark (POST summarize, plan AS10)
                            '<q-menu anchor="bottom right" self="top right"><q-list dense style="min-width:220px;">' +
                                '<q-item clickable v-close-popup id="m-assist-summarize" :disable="convo.summarizeNext" @click="summarize(true)"><q-item-section>{{labels.summarizeEarlier}}</q-item-section></q-item>' +
                            '</q-list></q-menu></div>' +
                        '<q-btn v-for="action in actionsInMenu ? [] : pageActions" :key="action.source + (action.agent || action.screen)" flat round dense :icon="action.icon || \'sym_o_bolt\'" :aria-label="action.label"' +
                            ' :data-assist-page-action="action.agent || action.screen" @click="runPageAction(action)"><q-tooltip>{{action.label}}</q-tooltip></q-btn>' +
                        '<q-btn flat round dense icon="sym_o_edit_square" id="m-assist-new" :aria-label="labels.newConversation" @click="newConversation"><q-tooltip>{{labels.newConversation}}</q-tooltip></q-btn>' +
                        '<m-assist-private v-if="privateOn"></m-assist-private>' +
                        '<q-btn v-if="!slim" flat round dense icon="sym_o_history" id="m-assist-history" :class="{\'text-primary\': s.pane === \'history\'}" :aria-label="labels.history" @click="pane(\'history\')"><q-tooltip>{{labels.history}}</q-tooltip></q-btn>' +
                        '<q-btn flat round dense icon="sym_o_checklist" id="m-assist-tasks" :class="{\'text-primary\': s.pane === \'tasks\'}" :aria-label="labels.tasks" @click="pane(\'tasks\')">' +
                            '<q-badge v-if="s.taskCount" floating rounded color="negative">{{s.taskCount}}</q-badge><q-tooltip>{{labels.tasks}}</q-tooltip></q-btn>' +
                        '<q-btn flat round dense icon="sym_o_more_vert" id="m-assist-menu" :aria-label="labels.menu"><q-menu anchor="bottom right" self="top right"><q-list dense style="min-width:220px;">' +
                            '<template v-if="actionsInMenu"><q-item v-for="action in pageActions" :key="action.source + (action.agent || action.screen)" clickable v-close-popup :data-assist-page-action="action.agent || action.screen" @click="runPageAction(action)">' +
                                '<q-item-section avatar style="min-width:32px;"><q-icon :name="action.icon || \'sym_o_bolt\'" size="xs"></q-icon></q-item-section><q-item-section>{{action.label}}</q-item-section></q-item>' +
                                '<q-separator v-if="pageActions.length"></q-separator></template>' +
                            '<q-item v-if="slim" clickable v-close-popup id="m-assist-history" :active="s.pane === \'history\'" @click="pane(\'history\')"><q-item-section>{{labels.history}}</q-item-section></q-item>' +
                            '<q-item tag="label" clickable id="m-assist-follow-toggle"><q-item-section>{{labels.followOn}}</q-item-section>' +
                                '<q-item-section side><q-toggle dense :model-value="s.followOn" @update:model-value="toggleFollow"></q-toggle></q-item-section></q-item>' +
                            '<q-item v-if="memoryOn" tag="label" clickable id="m-assist-remember-toggle"><q-item-section>{{labels.remember}}</q-item-section>' +
                                '<q-item-section side><q-toggle dense :model-value="memoryGate.preference" @update:model-value="setRemember"></q-toggle></q-item-section></q-item>' +
                            '<q-item v-if="memoryOn" clickable v-close-popup id="m-assist-memory" :active="s.pane === \'memory\'" @click="pane(\'memory\')"><q-item-section>{{labels.memory}}</q-item-section></q-item>' +
                            '<q-item v-if="skillsOn" clickable v-close-popup id="m-assist-skills" :active="s.pane === \'skills\'" @click="pane(\'skills\')"><q-item-section>{{labels.mySkills}}</q-item-section></q-item>' +
                            '<q-item v-if="constitutionOn" clickable v-close-popup id="m-assist-constitution-item" :active="s.pane === \'constitution\'" @click="pane(\'constitution\')"><q-item-section>{{labels.constitution}}</q-item-section></q-item>' +
                            '<q-item v-if="!s.off.settings" clickable v-close-popup id="m-assist-settings-item" @click="openSettings"><q-item-section>{{labels.settings}}</q-item-section></q-item>' +
                        '</q-list></q-menu></q-btn>' +
                        '<q-btn v-if="canFloat && !floated" flat round dense icon="sym_o_picture_in_picture_alt" id="m-assist-undock" :aria-label="labels.undock" @click="undock">' +
                            '<q-tooltip>{{labels.undock}}</q-tooltip></q-btn>' +
                        '<q-btn flat round dense icon="sym_o_close" id="m-assist-close" :aria-label="labels.close" @click="close"></q-btn>' +
                    '</div>' +
                    '<m-assist-private-line v-if="privateOn"></m-assist-private-line>' +
                    '<div v-if="convo.summarizeNext" class="row items-center no-wrap q-px-sm q-pb-xs text-caption m-assist-summarize-next" id="m-assist-summarize-next">' +
                        '<q-icon name="sym_o_compress" size="xs" class="q-mr-xs"></q-icon><span class="col">{{labels.summarizeNext}}</span>' +
                        '<q-btn flat dense no-caps size="sm" color="primary" id="m-assist-summarize-undo" :label="labels.undo" @click="summarize(false)"></q-btn></div>' +
                    '<q-btn-toggle v-if="phone && !floated && canvasView" :model-value="\'chat\'" dense unelevated no-caps spread toggle-color="primary" class="q-mx-sm q-mb-xs" data-assist-canvas-tabs' +
                        ' :options="[{label: labels.chat, value: \'chat\', attrs: {\'data-assist-tab\': \'chat\'}}, {label: labels.canvas, value: \'canvas\', attrs: {\'data-assist-tab\': \'canvas\'}}]"' +
                        ' @update:model-value="(tab) => tab === \'canvas\' && canvasTab()"></q-btn-toggle>' +
                    '<div v-if="canvasHidden" class="q-px-sm q-pb-xs"><q-btn flat dense no-caps size="sm" color="primary" icon="sym_o_dashboard" id="m-assist-show-canvas"' +
                        ' :label="labels.showCanvas + \': \' + convo.canvas.title" @click="showCanvas"></q-btn></div>' +
                    '<div v-if="convo.status || elsewhere || convo.chips.length" class="q-px-sm q-pb-xs m-assist-subheader">' +
                        '<div v-if="convo.status" class="row items-center no-wrap text-caption m-assist-status" :class="{\'cursor-pointer m-assist-status--go\': toApproval}" id="m-assist-status"' +
                            ' :role="toApproval ? \'button\' : undefined" :tabindex="toApproval ? 0 : undefined" @click="showApproval" @keydown.enter.prevent="showApproval"><q-spinner-dots v-if="!paused" size="14px" class="q-mr-xs"></q-spinner-dots><q-icon v-else name="sym_o_pending_actions" color="warning" size="xs" class="q-mr-xs"></q-icon>{{convo.status}}</div>' +
                        '<div v-if="elsewhere" class="row items-center no-wrap text-caption" id="m-assist-elsewhere" data-assist-follow="elsewhere">{{labels.followingElsewhere}}<q-space></q-space>' +
                            '<q-btn flat dense no-caps size="sm" color="primary" id="m-assist-follow-here" :label="labels.followHere" @click="followHere"></q-btn></div>' +
                        '<div v-if="convo.chips.length" class="row q-gutter-xs" id="m-assist-chips">' +
                            '<q-chip v-for="chip in convo.chips" :key="chip.key" dense square size="sm" :clickable="chip.kind === \'navigate\'" :data-assist-chip="chip.kind" @click="showChip(chip)">' +
                                '{{chip.kind === \'navigate\' ? labels.opened : labels.filled}} {{chip.label}}<span v-if="chip.kind === \'navigate\'" class="text-primary q-ml-xs">{{labels.show}}</span></q-chip>' +
                        '</div>' +
                    '</div>' +
                    '<q-separator></q-separator>' +
                    '<m-assist-history v-if="s.pane === \'history\'" class="col"></m-assist-history>' +
                    '<m-assist-tasks v-else-if="s.pane === \'tasks\'" class="col"></m-assist-tasks>' +
                    '<m-assist-memory v-else-if="s.pane === \'memory\'" class="col"></m-assist-memory>' +
                    '<m-assist-skills v-else-if="s.pane === \'skills\'" class="col"></m-assist-skills>' +
                    '<m-assist-skill-editor v-else-if="s.pane === \'skill\' && s.skillEditor" class="col"></m-assist-skill-editor>' +
                    '<m-assist-constitution v-else-if="s.pane === \'constitution\' && constitutionOn" class="col"></m-assist-constitution>' +
                    '<template v-else>' +
                        '<m-assist-thread ref="thread" class="col"></m-assist-thread>' +
                        '<div v-if="handoffs.length || approvals.length || questions.length" class="m-assist-cards q-px-sm q-pt-xs">' +
                            '<m-assist-card v-for="card in handoffs" :key="\'h\' + card.handoffId" kind="handoff" :card="card"></m-assist-card>' +
                            '<m-assist-card v-for="card in questions" :key="\'q\' + card.questionId" kind="question" :card="card"></m-assist-card>' +
                        '</div>' +
                        '<m-assist-worker-bar v-if="convo.openedFrom" :from="convo.openedFrom"></m-assist-worker-bar><m-assist-composer v-else></m-assist-composer>' +
                    '</template>' +
                    '<m-reference-dialog v-if="constitutionDialog" :dialog="constitutionDialog"></m-reference-dialog>' +
                    '<m-assist-settings v-if="s.settings.open"></m-assist-settings>' +
                    '<div class="m-assist-announce" aria-live="polite" role="status">{{s.announce}}</div>' +
                '</div>'
    };

    // The canvas over the page (plan 4.11: it takes the page while chat stays docked): its title and version, Back to the page
    // and Close, the dialect's component (js/WebrootAssistCanvas.js, loaded on the first canvas), the problems the page
    // reported and Adjust. The page under it stays mounted (the root shows it again on Back).
    components["m-assist-canvas"] = {
        name: "mAssistCanvas",
        data() { return { adjust: "" }; },
        computed: {
            labels() { return labelsOf(this); },
            s() { return st(); },
            shown() { return assist.canvasShown(); },
            view() { return assist.canvasView(st().convo) || {}; },
            canvas() { return st().convo.canvas || {}; },
            dialect() { const found = assist.dialects.get(this.view.kind); return found ? found.component : null; },
            problems() { return (this.canvas.problems || []).slice(0, 5); },
            phone() { return this.$q.screen.width < 600; }
        },
        watch: { shown: { immediate: true, handler(value) { if (value) assist.loadCanvas(); } } },
        methods: {
            back() { assist.hideCanvas(); if (st().canvasPage || st().folded === "canvas") assist.openDrawer(); },
            inPage() { assist.canvasPageMode(); },
            backToChat() { assist.openDrawer(); },
            close() { assist.closeCanvas(); },
            onProblems(list) { if (!this.view.streaming) assist.canvasProblems(list); },
            onState(values) { if (!this.view.streaming) assist.canvasState(values); },
            onAction(action) { assist.canvasAction(action); },
            onNavigate(url) { assist.hideCanvas(); if (this.$root.setUrl) this.$root.setUrl(url); },
            sendAdjust() { const text = this.adjust; this.adjust = ""; assist.canvasAdjust(text, this.canvas.problems || []); }
        },
        template:
            '<div v-if="shown" class="m-assist-canvas q-pa-md" id="m-assist-canvas" data-assist-canvas :data-version="view.version" :data-streaming="view.streaming ? \'true\' : undefined">' +
                '<div class="row items-center no-wrap q-mb-sm m-assist-canvas-bar">' +
                    '<q-icon name="sym_o_dashboard" size="sm" class="q-mr-sm text-primary"></q-icon>' +
                    '<div class="text-h6 ellipsis" id="m-assist-canvas-title">{{view.title || labels.canvas}}</div>' +
                    '<q-badge outline color="primary" class="q-ml-sm">v{{view.version}}</q-badge>' +
                    '<q-spinner-dots v-if="view.streaming || view.updating" size="18px" class="q-ml-sm" :aria-label="labels.canvasUpdating"></q-spinner-dots>' +
                    '<q-space></q-space>' +
                    '<q-btn v-if="s.canvasPage" flat dense no-caps icon="sym_o_chat" :label="labels.backToChat" id="m-assist-canvas-chat" @click="backToChat"></q-btn>' +
                    '<q-btn v-else-if="s.open && !phone" flat round dense icon="sym_o_open_in_full" id="m-assist-canvas-page" :aria-label="labels.openInPage" @click="inPage"><q-tooltip>{{labels.openInPage}}</q-tooltip></q-btn>' +
                    '<q-btn flat dense no-caps icon="sym_o_arrow_back" :label="labels.backToPage" id="m-assist-canvas-back" @click="back"></q-btn>' +
                    '<q-btn flat round dense icon="sym_o_close" id="m-assist-canvas-close" :aria-label="labels.closeCanvas" @click="close"></q-btn>' +
                '</div>' +
                '<div v-if="!s.canvasLoaded || !dialect" class="q-pa-md m-muted">{{s.canvasError || labels.loading}}</div>' +
                '<component v-else :is="dialect" :program="view.program" :streaming="view.streaming" :artifact-id="view.artifactId" :version="view.version"' +
                    ' :initial-state="view.state" @problems="onProblems" @state="onState" @action="onAction" @navigate="onNavigate"></component>' +
                '<div v-if="problems.length" class="q-mt-md m-assist-canvas-problems" id="m-assist-canvas-problems">' +
                    '<div class="text-caption text-negative">{{labels.canvasProblems}}</div>' +
                    '<div v-for="(problem, index) in problems" :key="index" class="text-caption m-muted" data-assist-canvas-problem>{{problem.problem}} ({{problem.skill}})</div>' +
                '</div>' +
                '<div class="row items-center no-wrap q-mt-md q-gutter-sm m-assist-canvas-adjust">' +
                    '<q-input dense outlined v-model="adjust" :placeholder="labels.adjust" class="col" for="m-assist-canvas-adjust" @keydown.enter.prevent="sendAdjust"></q-input>' +
                    '<q-btn flat dense no-caps color="primary" :label="labels.adjustSend" id="m-assist-canvas-adjust-send" :disable="!adjust.trim()" @click="sendAdjust"></q-btn>' +
                '</div>' +
            '</div>'
    };

    // The thread: the rows of assist.threadRows, a log for screen readers (busy while a reply streams), the approval cards in
    // place of their step, and the empty state.
    components["m-assist-thread"] = {
        name: "mAssistThread",
        data() { return { openSteps: {}, pinned: true, editing: null, editText: "", reading: null }; },
        computed: {
            labels() { return labelsOf(this); },
            // reading an answer aloud where the page has moqui.speech and a way to read: the desktop shell's own speech (its
            // model or the server's gateway, plans/archive/Machine-Learning.md §2.10), else the drawer's speak call
            canRead() {
                return !!(moqui.speech && moqui.speech.speak)
                    && (!!(root.moquiDesktop && root.moquiDesktop.speech) || assist.features().speak === true);
            },
            convo() { return st().convo; },
            rows() { return assist.threadRows(this.convo); },
            prompts() { return st().prompts.list; },
            responseActions() { return assist.responseActions(); },
            codeActions() { return st().codeActionCount >= 0 ? assist.codeActions.list.slice() : []; },
            saveSkillOn() { return assist.featureOn("saveSkill"); },
            queuedOn() { return !st().off.queued; },
            streaming() { return !!this.convo.activeRunId; },
            modesOn() { return !!assist.modes; },
            // the approval cards by their tool call, the rest at the end
            approvalsByCall() {
                const out = {};
                Object.keys(this.convo.approvals).forEach((key) => { const card = this.convo.approvals[key]; if (card.toolCallId) out[card.toolCallId] = card; });
                return out;
            },
            // what Plan approved itself (a plan's file), what the user's leave for a document let through, and what Auto-approve did, has no card:
            // its step says it
            cardsByCall() {
                const out = {};
                Object.keys(this.approvalsByCall).forEach((key) => { const card = this.approvalsByCall[key]; if (card.decisionChannel !== "mode" && card.decisionChannel !== "grant" && !(card.auto && card.decisionChannel === "auto") && !card.once) out[key] = card; });
                return out;
            },
            loose() {
                const calls = {};
                this.rows.forEach((row) => { if (row.kind === "step") calls[row.toolCallId] = true; });
                return Object.keys(this.convo.approvals).map((key) => this.convo.approvals[key]).filter((card) => (!card.toolCallId || !calls[card.toolCallId]) && !(assist.workers && assist.workers.isWorkers(this.convo, card)));
            },
            // the workers that wait for the user, each brought into view as an approval is
            askingWorkers() { return assist.workers && !this.convo.openedFrom ? this.convo.tasks.filter((task) => assist.workers.stateOf(this.convo, task, this.labels).asks).map((task) => task.taskId) : []; },
            // the approvals that wait on the user, in the order they came (issue 206: each is brought into view)
            pendingIds() { return Object.keys(this.convo.approvals).filter((key) => this.convo.approvals[key].status === "pending"); },
            scrollKey() {
                const last = this.rows[this.rows.length - 1];
                const cards = Object.keys(this.convo.approvals).map((key) => key + "=" + this.convo.approvals[key].status).join(",");
                return this.rows.length + ":" + (last && last.text ? last.text.length : 0) + ":" + this.loose.length + ":" + cards;
            }
        },
        watch: {
            scrollKey() { this.$nextTick(() => { if (this.pinned && this.$el && this.$el.scrollTo) this.$el.scrollTop = this.$el.scrollHeight; }); },
            // a new approval: the run waits on it, so it is scrolled into view even when the user has scrolled up
            pendingIds(now, before) {
                const fresh = now.filter((id) => !before || before.indexOf(id) < 0);
                if (fresh.length) this.$nextTick(() => this.showApproval(fresh[fresh.length - 1]));
            },
            askingWorkers(now, before) {
                const fresh = now.filter((id) => !before || before.indexOf(id) < 0);
                if (!fresh.length) return;
                st().announce = this.labels.workerAsks;
                this.$nextTick(() => this.inView('[data-assist-worker="' + fresh[fresh.length - 1] + '"]'));
            }
        },
        // another pane (History, the Rules) unmounts the thread: back on it, it is where the user left it; while it is at the
        // end it stays there as what is drawn grows (a card's body, Preview, an answer's Markdown)
        mounted() {
            const kept = assist.threadScroll;
            this.$nextTick(() => this.restoreScroll(kept));
            if (root.ResizeObserver && this.$refs.rows) {
                this.grow = new root.ResizeObserver(() => { if (this.pinned && this.$el) this.$el.scrollTop = this.$el.scrollHeight; });
                this.grow.observe(this.$refs.rows);
            }
            assist.threadVm = this;
        },
        beforeUnmount() {
            if (this.grow) this.grow.disconnect();
            if (assist.threadVm === this) assist.threadVm = null;
        },
        methods: {
            // an approval card in view: at the nearest edge, or its end (its buttons) when it is taller than the thread; answers
            // the card's element
            showApproval(approvalId) { return this.inView('[data-approval-id="' + String(approvalId).replace(/["\\]/g, "\\$&") + '"]'); },
            // the card of one task in view and focused, as a link to it asks; one that is not there leaves the thread as it is
            showTask(taskId) {
                const row = this.inView('[data-assist-worker="' + String(taskId).replace(/["\\]/g, "\\$&") + '"]');
                if (row && row.focus) row.focus({ preventScroll: true });
                return !!row;
            },
            // the status line's jump to the first worker that waits
            firstWorker() { return this.askingWorkers.length ? this.showTask(this.askingWorkers[0]) : false; },
            inView(selector) {
                const el = this.$el;
                const card = el && el.querySelector ? el.querySelector(selector) : null;
                if (!card) return null;
                const box = card.getBoundingClientRect();
                const top = box.top - el.getBoundingClientRect().top - el.clientTop + el.scrollTop;
                const bottom = top + box.height;
                if (box.height > el.clientHeight || bottom > el.scrollTop + el.clientHeight) el.scrollTop = bottom - el.clientHeight + 8;
                else if (top < el.scrollTop) el.scrollTop = Math.max(0, top - 8);
                this.onScroll();
                return card;
            },
            // the status line's jump: the first approval waiting, in view, with its Approve focused
            firstApproval() {
                const id = this.pendingIds[0];
                const card = id ? this.showApproval(id) : null;
                const button = card ? card.querySelector('[data-assist-action="approve"]') : null;
                if (button && button.focus) button.focus({ preventScroll: true });
                return !!card;
            },
            // where the user left it (kept: assist.threadScroll as it was), else at the end; also after a move to or from a float
            restoreScroll(kept) {
                if (!this.$el) return;
                if (kept && !kept.pinned) { this.pinned = false; this.$el.scrollTop = kept.top; }
                else { this.pinned = true; this.$el.scrollTop = this.$el.scrollHeight; }
            },
            // the agent kept a fact: Forget takes it back (the user's own row)
            forgetRemembered(row) { assist.memoryOp("forget", { memoryId: row.memoryId }).then((ok) => { if (ok) row.forgotten = true; }); },
            onScroll() {
                const el = this.$el;
                this.pinned = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
                assist.threadScroll = { top: el.scrollTop, pinned: this.pinned };
            },
            toggleStep(key) { this.openSteps = Object.assign({}, this.openSteps, { [key]: !this.openSteps[key] }); },
            stepIcon(status) { return status === "done" ? "sym_o_check_circle" : status === "failed" ? "sym_o_error" : status === "denied" ? "sym_o_block" : status === "running" ? "sym_o_pending" :
                status === "waiting" ? "sym_o_pending_actions" : "sym_o_help"; },
            resend(row) { assist.resend(row.clientMessageId); },
            drop(row) { assist.dropLocal(row.clientMessageId); },
            retry() { assist.retry(); },
            copy(text) { if (root.navigator && root.navigator.clipboard) root.navigator.clipboard.writeText(text); },
            // Read aloud an answer (moqui.speech: this device's model, the server's, or the browser's where allowed); again
            // stops it
            readAloud(row) {
                if (this.reading && this.reading.key === row.key) { this.reading.handle.stop(); return; }
                const text = assist.speakableText(row.text);
                if (!text || !moqui.speech) return;
                const handle = moqui.speech.speak(text, { language: assist.language() || undefined, held: assist.besidePrivate() });
                const reading = this.reading = { key: row.key, handle };
                handle.done.catch((err) => { st().error = this.labels.readFailed + (err && err.message ? ": " + err.message : ""); })
                    .finally(() => { if (this.reading === reading) this.reading = null; });
            },
            rate(row, rating) { assist.feedback(row.messageId, row.feedback && row.feedback.rating === rating ? "" : rating); },
            doneText(row) { return assist.doneText(row); },
            earlier() { assist.loadEarlier(); },
            choosePrompt(prompt) { assist.choosePrompt(prompt); },
            citations(row) { return assist.documentCitations(row); },
            openDocument(ref, at) { return assist.openDocument(ref, at); },
            attachmentUrl(id) { return assist.attachmentUrl(id); },
            sizeText(size) { return assist.sizeText(size); },
            respond(action, row) { assist.runResponseAction(action, row.text); },
            // the last code block of an answer, for the page's code actions
            codeOf(row) { if (!this.codeActions.length) return null; const blocks = assist.codeActions.blocks(row.text); return blocks.length ? blocks[blocks.length - 1] : null; },
            runCode(action, row) { const block = this.codeOf(row); if (block) action.run(block.code, block.language, row); },
            saveSkill(row) { assist.draftSkill(row.runId); },
            busyQueued(row) { return !!st().busy["queued:" + row.inputId]; },
            pasteQueued(event) { if (assist.auto && event.clipboardData) assist.auto.pasted(event.clipboardData.getData("text/plain")); },
            editQueued(row) { this.editing = row.key; this.editText = row.text; },
            saveQueued(row) {
                const text = this.editText;
                if (!String(text).trim()) return;
                assist.changeQueued(row.inputId, "edit", text).then(() => { this.editing = null; });
            },
            cancelQueued(row) { assist.changeQueued(row.inputId, "cancel"); }
        },
        template:
            '<div class="m-assist-thread scroll q-pa-sm" id="m-assist-thread" role="log" :aria-busy="streaming ? \'true\' : \'false\'" @scroll="onScroll"><div ref="rows" class="m-assist-thread-rows">' +
                '<div v-if="convo.hasEarlier" class="text-center q-mb-sm"><q-btn flat dense no-caps size="sm" :label="labels.earlier" @click="earlier"></q-btn></div>' +
                '<div v-if="!rows.length && !loose.length" class="m-assist-empty text-center q-pa-lg m-muted" id="m-assist-empty">{{labels.empty}}' +
                    '<div v-if="prompts.length" class="q-mt-md m-assist-prompts" id="m-assist-prompts-empty">' +
                        '<q-chip v-for="(prompt, index) in prompts" :key="prompt.promptId || index" clickable dense :icon="prompt.send ? \'sym_o_send\' : undefined" data-assist-prompt' +
                            ' :data-send="prompt.send ? \'true\' : \'false\'" @click="choosePrompt(prompt)">{{prompt.label || prompt.text}}</q-chip></div>' +
                '</div>' +
                '<template v-for="row in rows" :key="row.key">' +
                    '<div v-if="row.kind === \'user\'" class="m-assist-user q-mb-sm" data-assist-item="user" :data-assist-local="row.local || undefined">' +
                        '<div class="m-assist-bubble"><template v-for="(segment, index) in row.segments" :key="index">' +
                            '<span v-if="segment.text !== undefined" class="m-assist-pre">{{segment.text}}</span>' +
                            '<q-chip v-else dense square size="sm" icon="sym_o_link" class="m-assist-record-chip">{{segment.chip.label}}</q-chip>' +
                        '</template></div>' +
                        '<div v-if="row.documents && row.documents.length" class="row justify-end q-gutter-xs q-mt-xs">' +
                            '<q-btn v-for="doc in row.documents" :key="doc.part" flat dense no-caps icon="sym_o_description" :disable="!doc.ref" :data-assist-document="doc.ref"' +
                            ' @click="openDocument(doc.ref)">{{doc.ref}} {{doc.fileName}} {{doc.reasonCode}}</q-btn></div>' +
                        '<div v-if="row.files && row.files.length" class="row justify-end q-gutter-xs q-mt-xs m-assist-files">' +
                            '<a v-for="file in row.files" :key="file.attachmentId" class="m-assist-file" :href="attachmentUrl(file.attachmentId)" :download="file.fileName || true" target="_blank" rel="noopener"' +
                                ' :data-assist-file="file.attachmentId" :title="file.mediaType"><q-icon name="sym_o_attach_file" size="xs"></q-icon>{{file.fileName}} <span class="m-muted">{{sizeText(file.size)}}</span></a></div>' +
                        '<m-assist-images v-if="row.images && row.images.length" class="justify-end" :images="row.images"></m-assist-images>' +
                        '<div v-if="row.local === \'sending\'" class="text-caption m-muted text-right">{{labels.sending}}</div>' +
                        '<div v-else-if="row.local === \'failed\'" class="text-caption text-negative text-right">{{labels.notSent}}{{row.error ? \': \' + row.error : \'\'}}' +
                            '<q-btn flat dense no-caps size="sm" :label="labels.retry" data-assist-action="resend" @click="resend(row)"></q-btn><q-btn flat dense round size="sm" icon="sym_o_close" :aria-label="labels.discard" @click="drop(row)"><q-tooltip>{{labels.discard}}</q-tooltip></q-btn></div>' +
                    '</div>' +
                    '<div v-else-if="row.kind === \'text\'" class="m-assist-answer q-mb-sm" data-assist-item="assistant" :data-message-id="row.messageId">' +
                        '<m-assist-markdown :text="row.text" :invented="row.invented" :chips="row.chips" :streaming="row.streaming" :run-id="row.runId ? String(row.runId) : null"></m-assist-markdown>' +
                        '<div v-if="!row.streaming && row.messageId && row.text" class="row items-center no-wrap m-assist-actions">' +
                            '<q-btn flat round dense size="xs" icon="sym_o_content_copy" :aria-label="labels.copy" @click="copy(row.text)"></q-btn>' +
                            '<q-btn v-if="canRead" flat round dense size="xs" :icon="reading && reading.key === row.key ? \'sym_o_stop_circle\' : \'sym_o_volume_up\'" data-assist-action="read-aloud"' +
                                ' :aria-label="reading && reading.key === row.key ? labels.stopReading : labels.readAloud" @click="readAloud(row)"><q-tooltip>{{reading && reading.key === row.key ? labels.stopReading : labels.readAloud}}</q-tooltip></q-btn>' +
                            '<q-btn flat round dense size="xs" icon="sym_o_thumb_up" :color="row.feedback && row.feedback.rating === \'up\' ? \'primary\' : undefined" :aria-label="labels.up" @click="rate(row, \'up\')"></q-btn>' +
                            '<q-btn flat round dense size="xs" icon="sym_o_thumb_down" :color="row.feedback && row.feedback.rating === \'down\' ? \'negative\' : undefined" :aria-label="labels.down" @click="rate(row, \'down\')"></q-btn>' +
                            '<q-btn v-for="action in responseActions" :key="action.key" flat round dense size="xs" :icon="action.icon || \'sym_o_bolt\'" :aria-label="action.label"' +
                                ' :data-assist-response-action="action.key" @click="respond(action, row)"><q-tooltip>{{action.label}}</q-tooltip></q-btn>' +
                            '<template v-if="codeOf(row)"><q-btn v-for="action in codeActions" :key="action.key" flat no-caps dense size="xs" :icon="action.icon || \'sym_o_code\'" :label="action.label"' +
                                ' :data-assist-code-action="action.key" @click="runCode(action, row)"></q-btn></template>' +
                        '</div>' +
                    '</div>' +
                    '<div v-else-if="row.kind === \'reasoning\' || row.kind === \'thinking\'" class="m-assist-thought text-caption m-muted q-mb-xs" data-assist-item="reasoning">' +
                        '<span class="cursor-pointer" @click="toggleStep(row.key)"><q-icon name="sym_o_psychology" size="xs"></q-icon> {{labels.thought}}</span>' +
                        '<div v-if="openSteps[row.key] || row.kind === \'thinking\'" class="m-assist-pre q-pl-md">{{row.text}}</div>' +
                    '</div>' +
                    '<template v-else-if="row.kind === \'step\'">' +
                        '<div class="m-assist-step text-caption q-mb-xs" data-assist-item="step" :data-tool="row.name" :data-status="row.status">' +
                            '<div class="row items-center no-wrap cursor-pointer" @click="toggleStep(row.key)">' +
                                '<q-spinner v-if="row.status === \'running\'" size="14px" class="q-mr-xs"></q-spinner><q-icon v-else :name="stepIcon(row.status)" size="xs" :color="row.isError ? \'negative\' : undefined" class="q-mr-xs"></q-icon>' +
                                '<span class="ellipsis" :title="row.title">{{row.title}}</span><span v-if="row.brief" class="m-assist-step-brief q-pl-sm">{{row.brief}}</span></div>' +
                            '<div v-if="row.output" class="m-assist-step-output ellipsis" aria-hidden="true">{{row.output}}</div>' +
                            '<m-assist-images v-if="row.images && row.images.length" :images="row.images"></m-assist-images>' +
                            '<div v-if="openSteps[row.key]" class="m-assist-step-detail q-pl-md">' +
                                '<q-btn v-for="citation in citations(row)" :key="citation.cite" flat no-caps dense size="sm" icon="sym_o_description" :data-assist-cite="citation.cite"' +
                                    ' :label="citation.label" @click="openDocument(citation.ref, citation.at)"></q-btn>' +
                                '<div class="m-assist-pre">{{row.arguments}}</div><div v-if="row.result" class="m-assist-pre q-mt-xs">{{row.result}}</div>' +
                                '<q-btn flat dense no-caps size="xs" icon="sym_o_content_copy" :label="labels.copy" @click="copy(row.arguments + \'\\n\' + row.result)"></q-btn>' +
                            '</div>' +
                            '<m-assist-step-mode v-if="modesOn" :tool-call-id="row.toolCallId" :approval="approvalsByCall[row.toolCallId]"></m-assist-step-mode>' +
                            '<m-assist-step-tool v-if="approvalsByCall[row.toolCallId]" :approval="approvalsByCall[row.toolCallId]"></m-assist-step-tool>' +
                        '</div>' +
                        '<m-assist-card v-if="cardsByCall[row.toolCallId]" kind="approval" :card="cardsByCall[row.toolCallId]"></m-assist-card>' +
                    '</template>' +
                    '<m-assist-workers v-else-if="row.kind === \'workers\'" :tasks="row.tasks"></m-assist-workers>' +
                    '<div v-else-if="row.kind === \'done\'" class="m-assist-done text-caption m-muted q-mb-sm" data-assist-item="done" :data-state="row.state">' +
                        '<span v-if="row.failed" class="text-negative">{{row.errorText || row.errorCode || labels.errorTitle}} </span>{{doneText(row)}}' +
                        '<q-btn v-if="row.failed && !row.woken" flat dense no-caps size="sm" :label="labels.retry" data-assist-action="retry" @click="retry"></q-btn>' +
                        '<q-btn v-if="row.completed && saveSkillOn" flat dense no-caps size="sm" icon="sym_o_school" :label="labels.saveSkill" data-assist-action="save-skill" @click="saveSkill(row)"></q-btn>' +
                    '</div>' +
                    '<div v-else-if="row.kind === \'queued\'" class="m-assist-user m-assist-queued q-mb-sm" data-assist-item="queued" :data-input-id="row.inputId">' +
                        '<div v-if="editing === row.key" class="m-assist-queued-edit">' +
                            '<q-input v-model="editText" type="textarea" autogrow dense outlined autofocus data-assist-queued-text @paste="pasteQueued" @keydown.enter.exact.prevent="saveQueued(row)" @keydown.esc.prevent.stop="editing = null"></q-input>' +
                            '<div class="row justify-end q-gutter-xs q-mt-xs"><q-btn flat dense no-caps size="sm" :label="labels.cancel" @click="editing = null"></q-btn>' +
                                '<q-btn unelevated dense no-caps size="sm" color="primary" :label="labels.save" :loading="busyQueued(row)" :disable="!editText.trim()" data-assist-action="queued-save" @click="saveQueued(row)"></q-btn></div>' +
                        '</div>' +
                        '<div v-else class="m-assist-bubble"><span class="m-assist-pre">{{row.text}}</span></div>' +
                        '<div class="text-caption m-muted text-right">{{labels.queued}}' +
                            '<template v-if="row.inputId && queuedOn && editing !== row.key"><q-btn flat dense no-caps size="sm" :label="labels.edit" data-assist-action="queued-edit" @click="editQueued(row)"></q-btn>' +
                                '<q-btn flat dense no-caps size="sm" :label="labels.cancel" :loading="busyQueued(row)" data-assist-action="queued-cancel" @click="cancelQueued(row)"></q-btn></template></div>' +
                    '</div>' +
                    '<div v-else-if="row.kind === \'spoken\'" class="m-assist-spoken text-caption m-muted q-mb-sm row no-wrap" data-assist-item="spoken" :data-by="row.by">' +
                        '<q-icon :name="row.by === \'user\' ? \'sym_o_mic\' : \'sym_o_graphic_eq\'" size="xs" class="q-mr-xs q-mt-xs" :aria-label="row.by === \'user\' ? labels.saidYou : labels.saidVoice"></q-icon><span class="col">{{row.text}}</span></div>' +
                    '<div v-else-if="row.kind === \'note\' && row.memoryId" class="m-assist-note text-caption q-mb-sm row items-center no-wrap" data-assist-item="note" :data-assist-remembered="row.memoryId">' +
                        '<span class="col">{{row.forgotten ? labels.forgotten : labels.remembered}}: {{row.remembered}}</span>' +
                        '<q-btn v-if="!row.forgotten" flat dense no-caps size="sm" color="primary" :label="labels.forget" data-assist-action="remembered-forget" @click="forgetRemembered(row)"></q-btn></div>' +
                    '<div v-else-if="row.kind === \'note\' && row.lessonId" class="m-assist-note text-caption q-mb-sm" data-assist-item="note" :data-assist-lesson="row.lessonId">{{labels.lessonKept}} {{row.anchor}}: {{row.lesson}}</div>' +
                    '<div v-else-if="row.kind === \'note\'" class="m-assist-note text-caption q-mb-sm m-assist-pre" data-assist-item="note">{{row.text}}</div>' +
                '</template>' +
                '<m-assist-card v-for="card in loose" :key="\'a\' + card.approvalId" kind="approval" :card="card"></m-assist-card>' +
            '</div></div>'
    };

    // An assistant text as sanitized Markdown (assist.renderMarkdown, then DOMPurify), drawn again at most once a frame while it
    // streams; an application link goes through the shell, as the user's own navigation.
    let markdownLoad = null;
    const loadMarkdown = () => markdownLoad || (markdownLoad = Promise.all([
        moqui.loadScript("/libs/marked/marked.umd.min.js", null, () => !!root.marked),
        moqui.loadScript("/libs/dompurify/purify.min.js", null, () => !!root.DOMPurify)
    ]).catch((err) => { markdownLoad = null; throw err; }));
    components["m-assist-markdown"] = {
        name: "mAssistMarkdown",
        // strict: a canvas's Markdown (no external link, no image of any kind)
        // runId: the run of the message, whose Constitution references a link may be (opened in the reference dialog)
        props: { text: String, invented: Array, chips: Object, streaming: Boolean, strict: Boolean, runId: String },
        data() { return { html: "", failed: false, frame: null }; },
        template: '<div class="m-assist-markdown m-markdown" @click="onClick"><div v-if="failed" class="m-assist-pre">{{text}}</div><div v-else class="m-markdown-body" v-html="html"></div></div>',
        watch: { text() { this.schedule(); }, invented() { this.schedule(); } },
        // a middle click is an auxclick, not a click: it goes through onClick too (an external link that carries data)
        mounted() { this.schedule(); if (this.$el && this.$el.addEventListener) this.$el.addEventListener("auxclick", this.onClick); },
        beforeUnmount() { if (this.frame && root.cancelAnimationFrame) root.cancelAnimationFrame(this.frame); },
        methods: {
            schedule() {
                if (this.frame) return;
                const raf = root.requestAnimationFrame || ((fn) => setTimeout(fn, 16));
                this.frame = raf(() => { this.frame = null; this.render(); });
            },
            render() {
                const text = this.text || "";
                loadMarkdown().then(() => {
                    const html = assist.renderMarkdown(root.marked, text, { invented: this.invented, chips: this.chips, linkBase: this.$root.linkBasePath || "/qapps",
                        strict: this.strict });
                    this.html = assist.sanitize(root.DOMPurify, html, null, this.strict);
                    this.failed = false;
                    // a run's references are read once, so a click on one of them can open the dialog at once
                    if (this.runId && !this.strict && moqui.constitution && /https:\/\//.test(text)) moqui.constitution.runReferences(this.runId);
                }, () => { this.failed = true; });
            },
            onClick(event) {
                const anchor = event.target && event.target.closest ? event.target.closest("a[href]") : null;
                if (!anchor) return;
                const plain = !(event.ctrlKey || event.metaKey || event.shiftKey || event.button);
                // a link that is exactly one of this run's trusted Constitution references opens in the reference dialog
                const reference = plain && !anchor.hasAttribute("data-md-link") && this.runId && moqui.constitution
                    ? moqui.constitution.knownReference(this.runId, anchor.getAttribute("href")) : null;
                if (reference) {
                    event.preventDefault();
                    moqui.constitution.openReference(moqui.constitution.chatDialog(), { referenceId: reference.referenceId, runId: this.runId, title: reference.title }, anchor);
                    return;
                }
                // an external link that carries data opens only on the user's OK, whatever the click (a modified or middle
                // click too: auxclick)
                const href = anchor.getAttribute("href") || "";
                if (anchor.classList && anchor.classList.contains("m-assist-external") && assist.externalCarries(href)) {
                    event.preventDefault();
                    assist.confirmExternal(href).then((ok) => { if (ok) root.open(href, "_blank", "noopener,noreferrer"); });
                    return;
                }
                if (!plain || !anchor.hasAttribute("data-md-link")) return;
                event.preventDefault();
                const checked = assist.safePath(anchor.getAttribute("href"), null, { linkBase: this.$root.linkBasePath || "/qapps" });
                if (checked.ok) this.$root.setUrl(checked.url);
            }
        }
    };

    // A card: an approval (current → proposed, Approve, Edit in screen, Reject with feedback, Preview effects; collapsed once
    // decided, a conflict with Review again), a question or form (options with the recommended one marked, typed fields, free
    // text; the budget question's Continue and Stop) or a hand-off (the values Assist filled, Skip). No keyboard accelerators.
    // A change set's card body (approval kind "file", plans/archive/design-dev-aide.md 13.3): what it changes as artifacts, its files
    // with their counts and side (site or upstream), the titles a business user may word (emitted as edited arguments), and
    // Preview: this page rendered with the proposed text in place (a dev instance's preview token), nothing saved.
    components["m-assist-change-set"] = {
        name: "mAssistChangeSet",
        props: { card: Object, pending: Boolean },
        emits: ["arguments"],
        data() { return { values: {}, previewing: false }; },
        computed: {
            set() { return this.card.changeSet || {}; },
            rows() { return this.set.rows || []; },
            files() { return this.set.files || []; },
            editable() { return this.set.values || []; },
            entityChange() { return this.files.some((file) => /\/entity\//.test(file.file)); },
            // this page with the proposal in place; none on the Workspace, whose review shows the files
            previewSrc() {
                const path = (root.location && root.location.pathname) || "";
                if (!path || /\/dev\/Workspace/.test(path)) return "";
                const query = (root.location.search || "").replace(/^\?/, "");
                return path + "?" + (query ? query + "&" : "") + "moquiPreview=" + encodeURIComponent("approval:" + this.card.approvalId);
            }
        },
        methods: {
            t(text) { return moqui.t(text); },
            changed(index, value) {
                this.values[index] = value;
                // the edited titles written into the change set's arguments: the first title="old" of the file's changes
                const args = JSON.parse(JSON.stringify(this.card.arguments || {}));
                this.editable.forEach((item, at) => {
                    const now = this.values[at];
                    if (now === undefined || now === item.value) return;
                    const file = (args.files || [])[item.file];
                    if (!file) return;
                    const from = 'title="' + item.value + '"';
                    const to = 'title="' + String(now).replace(/"/g, "&quot;") + '"';
                    const swap = (text) => (typeof text === "string" && text.indexOf(from) >= 0 ? text.replace(from, to) : text);
                    if (file.text) file.text = swap(file.text);
                    (file.ops || []).forEach((op) => { if (op.xml) op.xml = swap(op.xml); if (op.value === item.value) op.value = now; });
                    (file.edits || []).forEach((edit) => { edit.new = swap(edit.new); });
                });
                this.$emit("arguments", args);
            }
        },
        template:
            '<div class="m-assist-change-set" data-assist-change-set>' +
                '<div v-for="(row, index) in rows" :key="index" class="text-caption" data-assist-change-row><span class="text-weight-medium">{{row.artifact}}</span>: {{row.change}}</div>' +
                '<div v-for="(item, index) in editable" :key="\'v\' + index" class="q-mt-xs">' +
                    '<q-input v-if="pending" dense outlined stack-label :label="item.label" :model-value="values[index] === undefined ? item.value : values[index]"' +
                        ' @update:model-value="changed(index, $event)" :data-assist-change-value="index"></q-input></div>' +
                '<div class="q-mt-xs">' +
                    '<div v-for="file in files" :key="file.file" class="text-caption m-muted" data-assist-change-file>' +
                        '<q-icon :name="file.side === \'site\' ? \'sym_o_extension\' : \'sym_o_lock\'" size="xs"></q-icon> {{file.file.split(\'/\').slice(-3).join(\'/\')}}' +
                        ' <span class="text-positive">+{{file.added}}</span> <span class="text-negative">−{{file.removed}}</span><span v-if="file.new"> (new)</span>' +
                        '<template v-if="file.deleted"> ({{t("deleted")}})<details v-if="file.removedText" data-assist-change-removed><summary>{{t("Its text")}}</summary>' +
                            '<pre class="text-negative" style="white-space:pre-wrap">{{file.removedText.replace(/^/gm, "−")}}</pre></details></template></div></div>' +
                '<div v-if="pending && previewSrc" class="q-mt-xs">' +
                    '<q-btn flat no-caps dense icon="sym_o_visibility" label="Preview" data-assist-action="preview-change-set" @click="previewing = !previewing"></q-btn>' +
                    '<div v-if="previewing" class="q-mt-xs">' +
                        '<div v-if="entityChange" class="text-caption m-muted">{{t("The new field\'s data appears after Accept, when its column is added.")}}</div>' +
                        '<iframe :src="previewSrc" title="Preview" style="width:100%;min-height:24rem;border:1px solid var(--m-border,rgba(0,0,0,.12));border-radius:4px" data-assist-change-preview></iframe>' +
                    '</div></div>' +
            '</div>'
    };
    assist.approvalRenderers.file = "m-assist-change-set";

    // The card body of a landing (approval kind "landing", docs/tools/Dev-AIDE.md Dev Assist): the branches of the conversation's
    // worktrees merged into their main trees. What decides comes first: where each lands, the specs that ran on exactly it, what is
    // live at once, what git runs; then each file, those that decide security before those that run here and the rest, opened by
    // itself. The server cuts what is long and says what it cut. Decided, it is the branches and the files.
    // A pending one offers a clean build (src/agent/clean_build.rs) where the card names its screen (cleanBuild): its progress is
    // asked every few seconds while it runs, and once it ended the card's specs are those the server reads again, its runs among them.
    components["m-assist-landing"] = {
        name: "mAssistLanding",
        props: { card: Object, pending: Boolean },
        data() { return { opened: {}, all: {}, clean: null, cleanError: "", cleanTimer: null }; },
        computed: {
            labels() { return labelsOf(this); },
            landing() { return this.card.landing || {}; },
            repositories() { return this.landing.repositories || []; },
            specs() { return Object.assign({ runs: [], notes: [], counts: "" }, this.landing.specs, this.clean && this.clean.specs); },
            cleanState() {
                const state = this.clean ? this.clean.state : "";
                return { passed: this.labels.landingCleanPassed, failed: this.labels.landingCleanFailed, stopped: this.labels.landingCleanStopped, error: this.labels.landingCleanError }[state] || "";
            },
            files() { return (this.landing.files || []).map((file, at) => Object.assign({ at }, file)); },
            // each part with its files: all of those with a mark, and of the others the first, with how many there are more
            groups() {
                const group = (key, label) => {
                    const all = this.files.filter((file) => (file.mark || "rest") === key);
                    const files = key !== "rest" || this.all[key] ? all : all.slice(0, 20);
                    return { key, label, files, count: all.length, more: all.length - files.length };
                };
                return [group("decides", this.labels.landingDecides), group("runs", this.labels.landingRuns), group("rest", this.labels.landingRest)].filter((one) => one.count);
            },
            several() { return this.repositories.length > 1; }
        },
        mounted() { if (this.pending && this.landing.cleanBuild) this.cleanAsk(); },
        beforeUnmount() { clearTimeout(this.cleanTimer); },
        methods: {
            open(file, event) { if (event.target.open) this.opened[file.at] = true; },
            cleanCall(name, method) {
                return moqui.request(assist.base() + this.landing.cleanBuild + "/" + name, { method, params: { approvalId: this.card.approvalId } })
                    .then((result) => result.json || {}, (err) => { throw (err && err.json && err.json.errors) || (err && err.status ? "HTTP " + err.status : "network"); });
            },
            cleanAsk() {
                clearTimeout(this.cleanTimer);
                this.cleanCall("cleanBuild", "GET").then((answer) => {
                    this.clean = answer;
                    if (answer.state === "running" && this.pending) this.cleanTimer = setTimeout(() => this.cleanAsk(), 3000);
                }, (error) => { this.cleanError = String(error); });
            },
            cleanStart() {
                this.cleanError = "";
                this.cleanCall("startCleanBuild", "POST").then(() => this.cleanAsk(), (error) => { this.cleanError = String(error); });
            },
            cleanStop() { this.cleanCall("stopCleanBuild", "POST").then(() => this.cleanAsk(), (error) => { this.cleanError = String(error); }); },
            lines(file) { return String(file.diff || "").replace(/\n$/, "").split("\n").map((text) => ({ text: text || " ", kind: { "+": "added", "-": "removed", "@": "place" }[text.charAt(0)] || null })); }
        },
        template:
            '<div class="m-assist-landing" data-assist-landing>' +
                '<div v-for="one in repositories" :key="one.label" class="q-mb-xs" data-assist-landing-into><div><span class="text-weight-medium">{{one.label}}</span>: {{one.branch}} <span class="m-muted">{{labels.landingInto}}</span> {{one.into}}</div>' +
                    '<details class="text-caption"><summary>{{labels.landingCommits}}: {{one.commitCount}}; {{one.signed ? labels.landingSigned : labels.landingUnsigned}}</summary>' +
                        '<div v-for="commit in one.commits" :key="commit.id" data-assist-landing-commit><span class="m-muted">{{commit.id}} {{commit.author}}:</span> {{commit.subject}}</div>' +
                        '<div v-if="one.olderCommits">{{one.olderCommits}} {{labels.landingOlder}}</div>' +
                        '<div class="q-mt-xs"><span class="m-muted">{{labels.landingMessage}}:</span><div class="m-assist-pre">{{one.message}}</div></div></details>' +
                    '<div v-if="one.notWhole" class="text-warning" data-assist-landing-whole>{{labels.landingNotWhole}}: {{one.notWhole}}. {{labels.landingWhole}} {{one.label}}: <code>{{one.diffCommand}}</code></div></div>' +
                '<template v-if="pending">' +
                    '<div class="q-mt-sm" data-assist-landing-specs><div class="text-caption text-weight-medium">{{labels.landingSpecs}}: {{specs.counts}}</div>' +
                        '<div v-for="(run, at) in specs.runs" :key="at" :class="run.passed ? \'text-positive\' : \'text-negative\'" :data-assist-landing-run="run.clean ? \'clean\' : null"><q-icon :name="run.passed ? (run.clean ? \'sym_o_verified\' : \'sym_o_check_circle\') : \'sym_o_cancel\'" size="xs" aria-hidden="true"></q-icon> {{run.line}}</div>' +
                        '<div v-for="note in specs.notes" :key="note" class="text-warning"><q-icon name="sym_o_warning" size="xs" aria-hidden="true"></q-icon> {{note}}</div></div>' +
                    '<div v-if="landing.cleanBuild && clean" class="q-mt-sm" data-assist-landing-clean><div class="text-caption text-weight-medium">{{labels.landingClean}}</div>' +
                        '<div v-if="clean.state === \'running\'" data-assist-landing-clean-line><q-spinner size="1em"></q-spinner> {{clean.line}}</div>' +
                        '<div v-else-if="cleanState" :class="clean.state === \'passed\' ? \'text-positive\' : \'text-warning\'" data-assist-landing-clean-state>{{cleanState}}</div>' +
                        '<div v-if="clean.error" class="m-assist-pre text-negative" data-assist-landing-clean-error>{{clean.error}}</div>' +
                        '<div v-for="(run, at) in clean.ran || []" :key="\'r\' + at" :class="run.passed ? \'text-positive\' : \'text-negative\'"><q-icon :name="run.passed ? \'sym_o_verified\' : \'sym_o_cancel\'" size="xs" aria-hidden="true"></q-icon> {{run.line}}</div>' +
                        '<div v-for="note in clean.notes || []" :key="note" class="text-warning"><q-icon name="sym_o_warning" size="xs" aria-hidden="true"></q-icon> {{note}}</div>' +
                        '<div v-if="clean.specsError" class="text-warning">{{clean.specsError}}</div>' +
                        '<q-btn v-if="clean.state === \'running\'" flat dense no-caps size="sm" icon="sym_o_stop" :label="labels.landingCleanStop" data-assist-action="landing-clean-stop" @click="cleanStop"></q-btn>' +
                        '<template v-else><q-btn flat dense no-caps size="sm" icon="sym_o_build" :label="labels.landingCleanBuild" :disable="clean.available === false || !!clean.busy" data-assist-action="landing-clean" @click="cleanStart"></q-btn>' +
                            '<div v-if="clean.available === false" class="text-warning" data-assist-landing-clean-why>{{labels.landingCleanNo}}: {{clean.reason}}</div>' +
                            '<div v-else-if="clean.busy" class="text-warning">{{clean.busy}}</div>' +
                            '<div v-else class="text-caption m-muted">{{labels.landingCleanAbout}}</div></template>' +
                        '<div v-if="cleanError" class="text-negative" data-assist-landing-clean-fault>{{cleanError}}</div></div>' +
                    '<div v-if="(landing.live || []).length" class="q-mt-sm" data-assist-landing-live><div class="text-caption text-weight-medium">{{labels.landingLive}}</div><div v-for="line in landing.live" :key="line">{{line}}</div></div>' +
                    '<template v-for="one in repositories" :key="one.label">' +
                        '<div v-if="(one.gitRuns || []).length" class="q-mt-sm text-warning" data-assist-landing-git>{{labels.landingGit}} {{one.label}}: {{one.gitRuns.join(", ")}}</div>' +
                        '<div v-if="(one.notRun || []).length" class="q-mt-sm" data-assist-landing-not-run>{{labels.landingNotRun}} {{one.label}}: {{one.notRun.join(", ")}}</div>' +
                        '<details v-if="one.otherCount" class="q-mt-sm" data-assist-landing-others><summary class="text-warning">{{labels.landingOthers}} {{one.label}}: {{one.otherCount}}</summary>' +
                            '<div v-for="path in one.others" :key="path" class="text-caption">{{path}}</div><div v-if="one.otherCount > one.others.length" class="text-caption">…</div></details></template>' +
                '</template>' +
                '<div v-for="group in groups" :key="group.key" class="q-mt-sm" :data-assist-landing-group="group.key"><div class="text-caption text-weight-medium" :class="group.key === \'decides\' ? \'text-warning\' : null">{{group.label}}: {{group.count}}</div>' +
                    '<details v-for="file in group.files" :key="file.at" class="m-assist-landing-file" :data-assist-landing-file="file.path" @toggle="open(file, $event)">' +
                        '<summary><span v-if="several" class="m-muted">{{file.repository}}: </span>{{file.path}} <span class="m-muted">{{file.change}} {{file.lines}}</span><span v-if="file.cut" class="text-warning" data-assist-landing-cut>{{"; " + file.cut}}</span><span v-if="file.why" class="m-assist-landing-why">{{file.why}}</span></summary>' +
                        '<template v-if="opened[file.at]"><div v-if="file.diff" class="m-assist-landing-diff" tabindex="0" role="region" :aria-label="file.path"><div v-for="(line, at) in lines(file)" :key="at" :data-line="line.kind">{{line.text}}</div></div></template></details>' +
                    '<q-btn v-if="group.more" flat dense no-caps size="sm" icon="sym_o_unfold_more" :label="labels.landingMore + \': \' + group.more" data-assist-action="landing-all" @click="all[group.key] = true"></q-btn></div>' +
                '<div v-if="landing.moreFiles" class="text-warning q-mt-xs" data-assist-landing-more>{{landing.moreFiles}}</div>' +
                '<div v-if="pending" class="text-caption m-muted q-mt-sm">{{labels.landingNoPush}}</div>' +
            '</div>'
    };
    assist.approvalRenderers.landing = "m-assist-landing";

    components["m-assist-card"] = {
        name: "mAssistCard",
        props: { kind: String, card: Object },
        data() { return { rejecting: false, feedback: "", editing: false, argsText: "", argsError: "", picked: [], values: {}, free: "", pastes: [], customArgs: null, confirmReturn: false,
            acting: false, actionError: "" }; },
        computed: {
            labels() { return labelsOf(this); },
            busy() { const b = st().busy; return !!(b["approval:" + this.card.approvalId] || b["question:" + this.card.questionId]); },
            previewing() { return !!st().busy["preview:" + this.card.approvalId]; },
            status() { return this.card.status || "pending"; },
            pending() { return this.status === "pending"; },
            canPreview() { const features = (st().bootstrap && st().bootstrap.features) || {}; return this.card.canPreview !== false && features.preview !== false; },
            editableArgs() { return this.card.targetKind && this.card.targetKind !== "screen" && !this.renderer && (this.card.arguments || (this.card.tool && this.card.tool.arguments)); },
            // a kind's own card body (a change set's artifacts and files)
            renderer() { return assist.approvalRenderers[this.card.targetKind] || null; },
            // a kind whose body has the buttons too
            own() { return assist.approvalCards[this.card.targetKind] || null; },
            badge() {
                if (this.own) return this.own.badge(this.card);
                const s = this.status;
                return { label: this.statusLabel, color: s === "executed" || s === "approved" ? "positive" : s === "rejected" || s === "failed" || s === "conflict" ? "negative" : "grey" };
            },
            icon() { return this.own ? this.own.icon : this.card.classification === "destructive" ? "sym_o_warning" : "sym_o_approval"; },
            // a screen's tool that changes one document: approving it is for the conversation, but where that cannot be
            documentAsk() {
                const doc = this.card.document;
                return doc ? this.labels[doc.once ? "toolAskOnce" : "toolAsk"].split("{title}").join(doc.title) : "";
            },
            approveLabel() { return this.documentAsk && !this.editing ? this.labels.toolAllow : this.card.targetKind === "file" ? this.labels.acceptAll : this.editing ? this.labels.approveEdited : this.labels.approve; },
            editLabel() { return this.card.targetKind === "file" ? this.labels.reviewInEditor : this.labels.editInScreen; },
            statusLabel() {
                const map = { approved: "approved", executing: "executing", executed: "executed", failed: "errorTitle", rejected: "rejected", expired: "expired",
                    conflict: "conflict", "handed-off": "handedOff", "unknown-outcome": "unknownOutcome", reverted: "reverted" };
                return this.labels[map[this.status]] || this.status;
            },
            options() { return (this.card.options || []).map((option) => (typeof option === "string" ? { label: option } : option)); },
            fields() { return this.card.fields || []; },
            budget() { return this.card.kind === "budget"; },
            handoffValues() { return this.card.values || []; },
            previewRows() { return (this.card.preview && this.card.preview.rows) || []; }
        },
        methods: {
            // that a screen's tool works on another page than the one shown now, or that this cannot be told as a value is hidden
            elsewhere() {
                const page = this.card.screenTool && this.card.screenTool.page;
                if (!page) return "";
                const read = (name) => { try { return decodeURIComponent(name); } catch (err) { return name; } };
                const names = (path) => String(path || "").split("?")[0].split("/").filter((name) => name).map(read).map((name, index) => (!index && name === "qapps" ? "apps" : name)).join("\n");
                const now = assist.pageNow(), given = page.parameters || {}, keys = Object.keys(given);
                const same = names(now.path) === names(page.path) && keys.every((key) => given[key] === "(hidden)" || String(now.parameters[key] === undefined ? "" : now.parameters[key]) === given[key]);
                return !same ? this.labels.toolOtherPage : keys.some((key) => given[key] === "(hidden)") ? this.labels.toolHiddenPage : "";
            },
            // The values in two parts: those shown, and under Details, closed, those that the tool's words say or that a screen's
            // form had, as the server folded them. A value of a page that is not the one shown now is shown all the same.
            changeParts() {
                const changes = this.card.changes || [], tool = this.card.screenTool, away = !!(tool && this.elsewhere());
                const folded = changes.filter((change) => change.folded && !(away && change.origin));
                const open = changes.filter((change) => folded.indexOf(change) < 0);
                const parts = open.length ? [{ key: "shown", rows: open }] : [];
                // what the words do not say whole is named on the fold
                const more = folded.filter((change) => change.more).map((change) => change.label || change.field).join(", ");
                return folded.length ? parts.concat({ key: "details", details: true, rows: folded, more, page: !!tool && !away && !!tool.page && this.pending }) : parts;
            },
            // the page has a line of its own but where Details has it
            pageOpen() {
                const tool = this.card.screenTool;
                return !!(tool && tool.page && this.pending) && !this.changeParts().some((part) => part.page);
            },
            pageText() {
                const tool = this.card.screenTool, given = tool.page.parameters || {};
                const query = Object.keys(given).map((key) => key + "=" + given[key]).join("&");
                const address = tool.page.path + (query ? "?" + query : "");
                return tool.screen + " (" + (address.length > 300 ? address.slice(0, 300) + "…" : address) + ")";
            },
            // how many characters there are that nobody sees, and which: each has a mark in its place (docs/ai/Assist.md, Approvals)
            hiddenText() {
                return hiddenSaid(this.card.hidden, this.labels);
            },
            // where a value comes from that the agent did not give
            originOf(change) { return change.origin ? " (" + (this.labels["from" + change.origin.charAt(0).toUpperCase() + change.origin.slice(1)] || change.origin) + ")" : ""; },
            approve() {
                let args = null;
                if (this.editing) {
                    try { args = JSON.parse(this.argsText); } catch (err) { this.argsError = String(err.message || err); return; }
                } else if (this.customArgs) args = this.customArgs;
                // an approval whose Approve acts in the page first (a terminal open): it answers the arguments to approve with
                const action = assist.approvalActions[this.card.targetName];
                if (action) {
                    let given = args || this.card.arguments || (this.card.tool && this.card.tool.arguments) || {};
                    if (typeof given === "string") { try { given = JSON.parse(given); } catch (err) { given = {}; } }
                    this.actionError = "";
                    this.acting = true;
                    return Promise.resolve().then(() => action(this.card, given))
                        .then((out) => assist.decide(this.card, "approve", { arguments: out }))
                        .catch((err) => { this.actionError = String((err && (err.message || err.errors)) || err); })
                        .finally(() => { this.acting = false; });
                }
                if (args) assist.decide(this.card, "approve", { arguments: args });
                else assist.decide(this.card, "approve");
            },
            edit() { assist.decide(this.card, "edit"); },
            startReject() { this.rejecting = true; },
            onPaste(event) { if (assist.auto) this.pastes = this.pastes.concat(assist.auto.pastedBy(event)); },
            marked(params) { return assist.auto ? assist.auto.toCard(params, this.pastes) : params; },
            reject() { assist.decide(this.card, "reject", this.marked({ feedback: this.feedback })); },
            // the agent's words, not the user's
            useAlternative(text) { this.feedback = text; this.pastes = this.pastes.concat(text); },
            preview() { assist.preview(this.card); },
            review() { assist.refresh(); },
            startEdit() {
                const args = this.card.arguments || (this.card.tool && this.card.tool.arguments) || {};
                this.argsText = typeof args === "string" ? args : JSON.stringify(args, null, 2);
                this.editing = true;
            },
            choose(option) {
                if (this.card.multi) {
                    const index = this.picked.indexOf(option.label);
                    if (index >= 0) this.picked.splice(index, 1); else this.picked.push(option.label);
                    return;
                }
                if (this.budget) assist.answer(this.card, { choice: option.label });
                else assist.answer(this.card, { choices: [option.label] });
            },
            submitAnswer() {
                const answer = {};
                if (this.card.multi && this.picked.length) answer.choices = this.picked.slice();
                if (this.fields.length) answer.values = Object.assign({}, this.values);
                if (this.free) answer.text = this.free;
                assist.answer(this.card, this.marked(answer));
            },
            skip() { assist.abandonHandoff(this.card, "skipped"); },
            // edits made in the page are not what Assist saves: said once before it goes on
            letAssistSave() {
                if (!this.confirmReturn && assist.handoffEdited(this.card, assist.gatherForms())) { this.confirmReturn = true; return; }
                this.confirmReturn = false;
                assist.returnHandoff(this.card);
            }
        },
        template:
            '<q-card flat bordered class="m-assist-card q-mb-sm" :data-assist-card="kind" :data-status="status" :data-approval-id="card.approvalId" :data-question-id="card.questionId" :data-handoff-id="card.handoffId">' +
                '<template v-if="kind === \'approval\'">' +
                    '<q-card-section class="q-pa-sm">' +
                        '<div class="row items-center no-wrap"><q-icon :name="icon" :color="card.classification === \'destructive\' ? \'negative\' : \'primary\'" size="xs" class="q-mr-xs"></q-icon>' +
                            '<div class="text-weight-medium ellipsis">{{card.summary || card.targetName}}</div><q-space></q-space>' +
                            '<q-badge v-if="!pending" outline :color="badge.color" data-assist-card-status>{{badge.label}}</q-badge></div>' +
                        '<div v-if="card.hidden" class="text-caption text-warning" data-assist-hidden>{{hiddenText()}}</div>' +
                        '<div v-if="card.record && card.record.label" class="q-mt-xs"><q-chip dense square size="sm" icon="sym_o_link">{{card.record.label}}</q-chip></div>' +
                        '<div v-if="card.risk && card.risk.risk" class="text-caption q-mt-xs" :class="card.risk.risk === \'irreversible\' ? \'text-negative\' : \'m-muted\'" data-assist-risk>{{labels.risk}}: {{card.risk.risk}} ({{labels.riskFrom}} {{card.risk.skill}})</div>' +
                        '<div v-if="pending && card.auto && card.auto.reason" class="text-caption q-mt-xs" data-assist-auto-reason>{{labels.autoAsks}}: {{card.auto.reason}}</div>' +
                        '<div v-if="documentAsk && pending" class="q-mt-xs" data-assist-document><div>{{documentAsk}}</div>' +
                            '<div v-if="card.document.readers" class="text-caption m-muted">{{labels.toolReaders}}: {{card.document.readers}}</div>' +
                            '<div v-if="(card.document.outside || []).length" class="text-caption text-warning" data-assist-outside>{{labels.toolOutside}}: {{card.document.outside.join(", ")}}</div>' +
                            '<div v-if="card.document.unknown" class="text-caption text-warning">{{labels.toolUnknown}}</div></div>' +
                        '<div v-if="card.screenTool && card.screenTool.again && pending" class="text-caption text-warning q-mt-xs" data-assist-again>{{labels.toolAgain}}</div>' +
                        '<div v-if="card.screenTool && card.screenTool.preview && pending" class="text-caption q-mt-xs"><span class="m-muted">{{labels.toolPreview}}:</span>' +
                            '<div class="m-assist-pre" data-assist-tool-preview>{{card.screenTool.preview}}</div></div>' +
                        '<div v-if="pageOpen()" class="text-caption q-mt-xs" style="overflow-wrap:anywhere" data-assist-tool-page>{{labels.toolPage}} {{pageText()}}' +
                            '<span v-if="elsewhere()" class="text-warning q-ml-xs" data-assist-other-page> {{elsewhere()}}</span></div>' +
                        '<component v-if="renderer" :is="renderer" :card="card" :pending="pending" class="q-mt-xs" @arguments="customArgs = $event"></component>' +
                        '<template v-else-if="pending || status === \'conflict\'">' +
                            '<component v-for="part in changeParts()" :key="part.key" :is="part.details ? \'details\' : \'div\'" :class="part.details ? \'text-caption q-mt-xs\' : null" :data-assist-details="part.details ? \'\' : null">' +
                                '<summary v-if="part.details" :class="part.more ? null : \'m-muted\'">{{part.more ? labels.toolDetailsMore.replace("{names}", part.more) : labels.toolDetails}}</summary>' +
                                '<div v-if="part.page" style="overflow-wrap:anywhere" data-assist-tool-page>{{labels.toolPage}} {{pageText()}}</div>' +
                                '<table v-if="part.rows.length" class="m-assist-changes" :class="part.details ? null : \'q-mt-xs\'"><tbody>' +
                                    '<tr v-for="change in part.rows" :key="change.field" :data-field="change.field"><td class="text-weight-medium">{{change.label || change.field}}<span v-if="change.origin" class="m-muted" :data-origin="change.origin">{{originOf(change)}}</span></td>' +
                                        '<td v-if="card.screenTool || change.origin"><span class="m-assist-proposed">{{change.proposed}}</span></td>' +
                                        '<td v-else><span class="m-assist-current">{{change.current === null || change.current === undefined || change.current === \'\' ? \'—\' : change.current}}</span> → <span class="m-assist-proposed">{{change.proposed}}</span></td></tr>' +
                                '</tbody></table></component></template>' +
                        '<div v-if="status === \'conflict\'" class="text-caption text-negative q-mt-xs">{{card.targetName}} {{labels.conflict}}</div>' +
                        '<div v-if="previewRows.length" class="m-assist-preview text-caption q-mt-xs" data-assist-preview>' +
                            '<div v-for="(row, index) in previewRows" :key="index">{{row.action}} {{row.entity}} {{row.key}}: <span v-for="field in row.fields || []" :key="field.field">{{field.field}} {{field.before}} → {{field.after}}; </span></div></div>' +
                        '<div v-if="card.preview && card.preview.ok === false" class="text-caption text-negative q-mt-xs">{{card.preview.error || card.preview.message}}</div>' +
                        '<div v-if="editing" class="q-mt-xs"><q-input v-model="argsText" type="textarea" autogrow dense outlined :label="labels.arguments" :error="!!argsError" :error-message="argsError" data-assist-args></q-input></div>' +
                        '<div v-if="actionError" class="text-caption text-negative q-mt-xs" data-assist-action-error>{{actionError}}</div>' +
                        '<div v-if="rejecting && pending" class="q-mt-xs"><q-input v-model="feedback" type="textarea" autogrow dense outlined autofocus :label="labels.feedback" data-assist-feedback @paste="onPaste" @drop="onPaste"></q-input>' +
                            '<div v-if="(card.alternatives || []).length" class="q-mt-xs"><q-chip v-for="alt in card.alternatives" :key="alt" dense clickable size="sm" @click="useAlternative(alt)">{{alt}}</q-chip></div></div>' +
                    '</q-card-section>' +
                    '<q-card-actions v-if="pending && !own" align="left" class="q-pt-none q-px-sm q-pb-sm q-gutter-xs">' +
                        '<template v-if="!rejecting">' +
                            '<q-btn unelevated no-caps dense color="primary" :label="approveLabel" :loading="busy || acting" data-assist-action="approve" @click="approve"></q-btn>' +
                            '<q-btn v-if="card.canEdit" unelevated no-caps dense class="m-btn-tonal" :label="editLabel" :disable="busy" data-assist-action="edit" @click="edit"></q-btn>' +
                            '<q-btn v-if="editableArgs && !editing" flat no-caps dense :label="labels.editArguments" data-assist-action="edit-arguments" @click="startEdit"></q-btn>' +
                            '<q-btn flat no-caps dense color="negative" :label="labels.reject" :disable="busy" data-assist-action="reject" @click="startReject"></q-btn>' +
                            '<q-btn v-if="canPreview" flat no-caps dense icon="sym_o_science" :label="labels.preview" :loading="previewing" data-assist-action="preview" @click="preview"><q-tooltip>{{labels.previewNote}}</q-tooltip></q-btn>' +
                        '</template>' +
                        '<q-btn v-else unelevated no-caps dense color="negative" :label="labels.rejectWith" :loading="busy" data-assist-action="reject-send" @click="reject"></q-btn>' +
                    '</q-card-actions>' +
                    '<q-card-actions v-else-if="status === \'conflict\'" class="q-pt-none q-px-sm q-pb-sm"><q-btn flat no-caps dense :label="labels.reviewAgain" data-assist-action="review" @click="review"></q-btn></q-card-actions>' +
                '</template>' +
                '<template v-else-if="kind === \'question\'">' +
                    '<q-card-section class="q-pa-sm">' +
                        '<div class="m-assist-pre">{{card.text}}</div>' +
                        '<div v-if="options.length" class="q-mt-xs q-gutter-xs">' +
                            '<q-btn v-for="option in options" :key="option.label" no-caps dense :unelevated="option.recommended || picked.indexOf(option.label) >= 0" :outline="!option.recommended && picked.indexOf(option.label) < 0" color="primary" :label="option.label" :disable="busy" :data-assist-option="option.label" @click="choose(option)">' +
                                '<q-badge v-if="option.recommended" floating color="positive" rounded>★</q-badge></q-btn>' +
                        '</div>' +
                        '<div v-for="field in fields" :key="field.name" class="q-mt-xs">' +
                            '<q-select v-if="field.options && field.options.length" v-model="values[field.name]" :options="field.options" emit-value map-options dense outlined stack-label :label="field.label + (field.required ? \' *\' : \'\')" :data-assist-field="field.name"></q-select>' +
                            '<q-checkbox v-else-if="field.type === \'boolean\'" v-model="values[field.name]" dense :label="field.label" :data-assist-field="field.name"></q-checkbox>' +
                            '<q-input v-else v-model="values[field.name]" dense outlined stack-label :type="field.type === \'number\' ? \'number\' : field.type === \'date\' ? \'date\' : \'text\'" :label="field.label + (field.required ? \' *\' : \'\')" :data-assist-field="field.name" @paste="onPaste" @drop="onPaste"></q-input>' +
                        '</div>' +
                        '<q-input v-if="card.freeText !== false && !budget" v-model="free" dense outlined class="q-mt-xs" :label="options.length ? labels.other : labels.answer" data-assist-free @keyup.enter="submitAnswer" @paste="onPaste" @drop="onPaste"></q-input>' +
                    '</q-card-section>' +
                    '<q-card-actions v-if="!budget && (fields.length || card.multi || card.freeText !== false)" class="q-pt-none q-px-sm q-pb-sm"><q-btn unelevated no-caps dense color="primary" :label="labels.answer" :loading="busy" data-assist-action="answer" @click="submitAnswer"></q-btn></q-card-actions>' +
                '</template>' +
                '<template v-else-if="kind === \'handoff\'">' +
                    '<q-card-section class="q-pa-sm" id="m-assist-handoff">' +
                        '<div class="text-weight-medium">{{card.lastOk === false || status === \'failed\' ? labels.handoffFailed : labels.handoff}}</div>' +
                        '<div v-for="value in handoffValues" :key="value.field" class="text-caption">{{value.label || value.field}}: <span class="m-assist-proposed">{{value.shown || value.value}}</span></div>' +
                        '<div v-if="card.hidden" class="text-caption text-warning" data-assist-hidden>{{hiddenText()}}</div>' +
                    '</q-card-section>' +
                    '<div v-if="confirmReturn" class="text-caption text-warning q-px-sm q-pb-xs" data-assist-return-edited>{{labels.returnEdited}}</div>' +
                    '<q-card-actions class="q-pt-none q-px-sm q-pb-sm"><q-btn flat no-caps dense color="primary" :label="confirmReturn ? labels.saveAnyway : labels.letAssistSave" :loading="status === \'returning\'" :disable="status === \'abandoning\'" data-assist-action="return" @click="letAssistSave"></q-btn>' +
                        '<q-btn flat no-caps dense :label="labels.skip" :loading="status === \'abandoning\'" :disable="status === \'returning\'" data-assist-action="skip" @click="skip"></q-btn></q-card-actions>' +
                '</template>' +
            '</q-card>'
    };

    // The composer: Enter sends, Shift+Enter is a new line, ↑ in an empty composer recalls the last message, / shows the
    // commands, @ picks a record from the palette's sources; Stop while the run works (the partial answer stays).
    components["m-assist-composer"] = {
        name: "mAssistComposer",
        data() { return { mention: null, mentionRows: [], mentionTimer: null, mentionSeq: 0, selected: 0 }; },
        computed: {
            labels() { return labelsOf(this); },
            s() { return st(); },
            draft: { get() { return st().draft; }, set(value) { st().draft = value; } },
            running() { return !!st().convo.activeRunId; },
            documentsOn() { return assist.featureOn("documents"); },
            attachOn() { return assist.featureOn("attachments"); },
            shareOn() { return !!(assist.share && assist.share.available()); },
            accept() { return (assist.limits().attachmentTypes || []).join(","); },
            uploading() { return st().attachments.some((file) => file.status === "uploading"); },
            dictation() { return assist.dictationNow(); },
            // listening for the name, where this device transcribes (the desktop app's shell)
            listenOn() { this.dictation; return assist.listenAvailable(); },
            // talking with the voice (js/WebrootAssistLive.js)
            talkOn() { return !!(assist.talk && assist.talk.offered()); },
            listenLabel() { return this.labels.listen.replace("{name}", assist.wakeName()); },
            listenText() {
                const state = st().listen.state;
                if (state === "transcribing") return this.labels.listenHeard;
                if (state === "named") return this.labels.listenNamed.replace("{name}", assist.wakeName());
                if (state === "hearing") return this.labels.listenHearing;
                if (state === "following") return this.labels.listenGoOn;
                if (state === "speaking") return this.labels.listenSpeaking;
                return this.labels.listeningFor.replace("{name}", assist.wakeName());
            },
            // the suggested prompts above the composer once the thread has rows (the empty state shows them before)
            prompts() { return st().convo.items.length || st().convo.notes.length ? st().prompts.list.slice(0, 4) : []; },
            commandHint() { return /^\/[a-z]*$/.test(this.draft) ? this.labels.help + (assist.modes ? assist.modes.help() : "") + (assist.isAdmin() ? " " + this.labels.adminHelp : "") : ""; },
            // the chip of the conversation's mode, for an agent that has modes (js/WebrootAssistModes.js)
            modesOn() { return !!assist.modes && assist.modes.list().length > 0; }
        },
        methods: {
            input() { return this.$el && this.$el.querySelector ? this.$el.querySelector("textarea") : null; },
            onKey(event) {
                if (assist.modes && assist.modes.key(event, !!this.commandHint || !!(this.mention && this.mentionRows.length))) return;
                if (this.mention && this.mentionRows.length && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
                    event.preventDefault();
                    const count = this.mentionRows.length;
                    this.selected = (this.selected + (event.key === "ArrowDown" ? 1 : count - 1)) % count;
                    return;
                }
                if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
                    event.preventDefault();
                    if (this.mention && this.mentionRows.length) { this.pick(this.mentionRows[this.selected]); return; }
                    this.send();
                    return;
                }
                if (event.key === "ArrowUp" && !this.draft) {
                    const mine = st().convo.items.filter((item) => item.role === "user");
                    const last = mine[mine.length - 1];
                    if (last) {
                        event.preventDefault();
                        this.draft = last.parts.filter((part) => part.kind === "text").map((part) => part.text).join("\n");
                        if (assist.auto) assist.auto.recalled(last, this.draft);
                    }
                }
            },
            onInput(value) {
                const text = value === undefined || value === null ? this.draft : String(value);
                const el = this.input();
                const mention = assist.mentionAt(text, el ? el.selectionStart : text.length);
                this.mention = mention;
                clearTimeout(this.mentionTimer);
                if (!mention) { this.mentionRows = []; return; }
                this.mentionTimer = setTimeout(() => this.searchMention(mention.query), 250);
            },
            // The skills whose name starts with or matches the query first (inserted as @name), then the records (chips).
            searchMention(query) {
                const seq = ++this.mentionSeq;
                if (!query) { this.mentionRows = []; return; }
                const none = () => ({});
                Promise.all([assist.call("mentions", { kind: "skills", q: query }).catch(none),
                    assist.call("mentions", { kind: "records", q: query, limit: 8 }).catch(none)]).then(([skills, records]) => {
                    if (seq !== this.mentionSeq) return;
                    const rows = [];
                    (skills.items || []).slice(0, 3).forEach((item) => { if (item && item.name) rows.push({ name: item.name, title: "@" + item.name, subtitle: item.description || "", key: "skill:" + item.name }); });
                    (records.groups || []).forEach((group) => (group.rows || []).forEach((row) => { if (row && row.recordEntity && row.recordId) rows.push(row); }));
                    this.mentionRows = rows.slice(0, 8);
                    this.selected = 0;
                }, () => { this.mentionRows = []; });
            },
            pick(row) {
                const out = assist.insertMention(this.draft, this.mention, row);
                this.draft = out.text;
                this.mention = null;
                this.mentionRows = [];
                this.$nextTick(() => { const el = this.input(); if (el) { el.focus(); el.setSelectionRange(out.caret, out.caret); } });
            },
            send() {
                const text = this.draft;
                if (!String(text).trim()) return;
                this.draft = "";
                assist.send(text, true);
            },
            stop() { assist.stop(); },
            talk() { assist.talk.toggle(); },
            choosePrompt(prompt) { assist.choosePrompt(prompt); },
            shareTab() { if (assist.share) assist.share.start(); },
            searchDrive(text) { assist.searchDrive(text); },
            pickDrive(file) { assist.pickDriveDocument(file); },
            pickFiles() { const el = this.$refs.files; if (el) el.click(); },
            onFiles(event) { const files = event.target.files; assist.addFiles(files); event.target.value = ""; },
            removeFile(file) { assist.removeAttachment(file.key); },
            sizeText(size) { return assist.sizeText(size); },
            hasFiles(data) { return !!(data && ((data.files && data.files.length) || Array.from(data.types || []).indexOf("Files") >= 0)); },
            onDragOver(event) { if (this.attachOn && this.hasFiles(event.dataTransfer)) event.preventDefault(); },
            onDrop(event) {
                if (assist.auto && event.dataTransfer && event.dataTransfer.getData) assist.auto.pasted(event.dataTransfer.getData("text/plain"));
                if (!this.attachOn || !event.dataTransfer || !event.dataTransfer.files || !event.dataTransfer.files.length) return;
                event.preventDefault();
                assist.addFiles(event.dataTransfer.files);
            },
            // a pasted file (an image from the clipboard) is attached; pasted text stays text, and is told as pasted
            onPaste(event) {
                const data = event.clipboardData;
                if (assist.auto && data && data.getData) assist.auto.pasted(data.getData("text/plain"));
                if (!this.attachOn || !data || !data.files || !data.files.length) return;
                event.preventDefault();
                assist.addFiles(data.files);
            },
            toggleDictation() { assist.toggleDictation(); },
            toggleListening() { assist.toggleListening(); }
        },
        template:
            '<div class="m-assist-composer q-pa-sm" id="m-assist-composer" @dragover="onDragOver" @drop="onDrop" @paste="onPaste">' +
                '<div v-if="s.error" class="text-caption text-negative q-mb-xs" id="m-assist-error">{{s.error}}</div>' +
                '<m-assist-image-note></m-assist-image-note>' +
                '<div v-if="prompts.length" class="row q-gutter-xs q-mb-xs m-assist-prompts" id="m-assist-prompts">' +
                    '<q-chip v-for="(prompt, index) in prompts" :key="prompt.promptId || index" clickable dense size="sm" :icon="prompt.send ? \'sym_o_send\' : undefined" data-assist-prompt' +
                        ' :data-send="prompt.send ? \'true\' : \'false\'" @click="choosePrompt(prompt)">{{prompt.label || prompt.text}}</q-chip></div>' +
                '<div v-if="s.driveSearch" class="q-mb-xs">' +
                    '<q-input outlined dense autofocus :label="labels.findFile" :model-value="s.driveSearch.text" debounce="250" :loading="s.driveSearch.busy" @update:model-value="searchDrive">' +
                    '<template #append><q-btn flat round dense icon="sym_o_close" :aria-label="labels.close" @click="s.driveSearch = null"></q-btn></template></q-input>' +
                    '<q-list dense bordered style="max-height:14rem;overflow:auto" v-if="s.driveSearch.files.length">' +
                    '<q-item v-for="hit in s.driveSearch.files" :key="[hit.driveId,hit.path].join()" clickable @click="pickDrive(hit)">' +
                    '<q-item-section><q-item-label>{{hit.name}}</q-item-label><q-item-label caption>{{hit.driveName}} / {{hit.path}}</q-item-label></q-item-section></q-item></q-list>' +
                    '<div v-else-if="s.driveSearch.text && !s.driveSearch.busy" class="text-caption">{{labels.noFiles}}</div></div>' +
                '<div v-if="s.attachments.length" class="row q-gutter-xs q-mb-xs" id="m-assist-attachments">' +
                    '<q-chip v-for="file in s.attachments" :key="file.key" dense square removable size="sm" :icon="file.status === \'failed\' ? \'sym_o_error\' : \'sym_o_attach_file\'"' +
                        ' :color="file.status === \'failed\' ? \'negative\' : undefined" :text-color="file.status === \'failed\' ? \'white\' : undefined" :title="file.error || file.mediaType"' +
                        ' :data-assist-attachment="file.status" :remove-aria-label="labels.remove" @remove="removeFile(file)">' +
                        '<q-spinner v-if="file.status === \'uploading\'" size="12px" class="q-mr-xs" :aria-label="labels.uploading"></q-spinner>{{file.fileName || file.name}}<span v-if="!file.document" class="q-ml-xs m-muted">{{sizeText(file.size)}}</span></q-chip>' +
                '</div>' +
                '<div v-if="s.webContext" class="row q-gutter-xs q-mb-xs" id="m-assist-web">' +
                    '<q-chip dense square removable size="sm" icon="sym_o_public" :title="s.webContext.url" :remove-aria-label="labels.remove" @remove="s.webContext = null">' +
                        '{{s.webContext.title || s.webContext.url}}</q-chip></div>' +
                '<div v-if="commandHint" class="text-caption m-muted q-mb-xs">{{commandHint}}</div>' +
                '<div v-if="s.listen.on" class="text-caption text-positive q-mb-xs row items-center no-gutter" id="m-assist-listening" role="status" :data-listen="s.listen.state">' +
                    '<q-icon name="sym_o_graphic_eq" class="q-mr-xs"></q-icon>{{listenText}}</div>' +
                '<m-assist-talk v-if="talkOn && s.talk.on"></m-assist-talk>' +
                '<q-list v-if="mention && mentionRows.length" dense bordered class="m-assist-mentions q-mb-xs" id="m-assist-mentions">' +
                    '<q-item v-for="(row, index) in mentionRows" :key="row.key || (row.recordEntity + row.recordId)" clickable dense :active="index === selected" @click="pick(row)">' +
                        '<q-item-section><q-item-label lines="1">{{row.title}}</q-item-label><q-item-label v-if="row.subtitle" caption lines="1">{{row.subtitle}}</q-item-label></q-item-section></q-item>' +
                '</q-list>' +
                '<div class="row items-end no-wrap q-gutter-x-xs">' +
                    '<template v-if="attachOn"><q-btn flat round dense icon="sym_o_attach_file" id="m-assist-attach" :aria-label="labels.attach" aria-haspopup="menu"><q-tooltip>{{labels.attach}}</q-tooltip>' +
                        '<q-menu class="m-assist-popup" anchor="top left" self="bottom left"><q-list dense>' +
                            '<q-item v-if="documentsOn" clickable v-close-popup @click="searchDrive(\'\')" data-assist-action="from-files"><q-item-section avatar><q-icon name="sym_o_folder" size="xs"></q-icon></q-item-section><q-item-section>{{labels.fromFiles}}</q-item-section></q-item>' +
                            '<q-item clickable v-close-popup @click="pickFiles" data-assist-action="attach-file"><q-item-section avatar><q-icon name="sym_o_attach_file" size="xs"></q-icon></q-item-section><q-item-section>{{labels.attachFile}}</q-item-section></q-item>' +
                            '<q-item clickable v-close-popup :disable="!shareOn" @click="shareTab" data-assist-action="share-tab"><q-item-section avatar><q-icon name="sym_o_screenshot_monitor" size="xs"></q-icon></q-item-section>' +
                                '<q-item-section><q-item-label>{{labels.shareTab}}</q-item-label><q-item-label caption>{{shareOn ? labels.shareTabNote : labels.shareTabNone}}</q-item-label></q-item-section></q-item>' +
                        '</q-list></q-menu></q-btn><m-assist-share></m-assist-share>' +
                        '<input ref="files" type="file" multiple :accept="accept" id="m-assist-file" style="display:none" @change="onFiles"></template>' +
                    '<q-btn v-if="dictation" flat round dense :icon="s.dictation.recording ? \'sym_o_stop_circle\' : \'sym_o_mic\'" :color="s.dictation.recording ? \'negative\' : undefined"' +
                        ' :loading="s.dictation.busy" id="m-assist-dictate" :data-assist-dictation="dictation" :data-recording="s.dictation.recording ? \'true\' : undefined"' +
                        ' :aria-label="s.dictation.recording ? labels.stopDictation : labels.dictate" @click="toggleDictation"><q-tooltip>{{s.dictation.recording ? labels.stopDictation : labels.dictate}}</q-tooltip></q-btn>' +
                    '<q-btn v-if="listenOn" flat round dense :icon="s.listen.on ? \'sym_o_hearing\' : \'sym_o_hearing_disabled\'" :color="s.listen.on ? \'positive\' : undefined"' +
                        ' id="m-assist-listen" :data-listen="s.listen.state" :aria-pressed="s.listen.on ? \'true\' : \'false\'" :aria-label="s.listen.on ? labels.stopListening : listenLabel" @click="toggleListening">' +
                        '<q-tooltip>{{s.listen.on ? labels.stopListening : listenLabel}}</q-tooltip></q-btn>' +
                    '<q-btn v-if="talkOn" flat round dense :icon="s.talk.on ? \'sym_o_voice_over_off\' : \'sym_o_record_voice_over\'" :color="s.talk.on ? \'negative\' : undefined" id="m-assist-talk"' +
                        ' :data-talk="s.talk.state" :aria-pressed="s.talk.on ? \'true\' : \'false\'" :aria-label="s.talk.on ? labels.talkStop : labels.talk" @click="talk"><q-tooltip>{{s.talk.on ? labels.talkStop : labels.talk}}</q-tooltip></q-btn>' +
                    '<q-input v-model="draft" type="textarea" autogrow dense outlined class="col m-assist-input" input-class="m-assist-textarea" :placeholder="labels.placeholder" for="m-assist-input" name="assistText" @keydown="onKey" @update:model-value="onInput"></q-input>' +
                    '<q-btn v-if="running" unelevated round dense color="negative" icon="sym_o_stop" id="m-assist-stop" :aria-label="labels.stop" @click="stop"><q-tooltip>{{labels.stop}}</q-tooltip></q-btn>' +
                    '<q-btn unelevated round dense color="primary" icon="sym_o_send" id="m-assist-send" :aria-label="labels.send" :disable="!draft.trim() || uploading" @click="send"></q-btn>' +
                '</div>' +
                '<m-assist-grants></m-assist-grants>' +
                '<m-assist-mode v-if="modesOn" class="q-mt-xs"></m-assist-mode>' +
            '</div>'
    };

    // Under the step of a screen's tool: what stays of one that failed, and Take back.
    components["m-assist-step-tool"] = {
        name: "mAssistStepTool",
        props: { approval: Object },
        computed: {
            labels() { return labelsOf(this); },
            stays() { return !!this.approval.stays || !!(this.approval.result && this.approval.result.stays); },
            busy() { return !!st().busy["takeBack:" + this.approval.approvalId]; }
        },
        methods: { takeBack() { assist.takeBack(this.approval); } },
        template: '<div v-if="stays" class="m-assist-step-mode text-negative" data-assist-tool-stays>{{labels.toolStays}}</div>' +
            '<div v-else-if="approval.takeBack === \'done\'" class="m-assist-step-mode m-muted" data-assist-taken-back>{{labels.takenBack}}</div>' +
            '<div v-else-if="approval.takeBack" class="m-assist-step-mode"><q-btn flat dense no-caps size="sm" icon="sym_o_undo" :label="labels.takeBack" :loading="busy" data-assist-action="take-back" @click="takeBack">' +
                '<q-tooltip>{{labels.takeBackNote}}</q-tooltip></q-btn></div>'
    };

    // Over the mode, the documents the agent may change in this conversation without asking, each with its end.
    components["m-assist-grants"] = {
        name: "mAssistGrants",
        computed: { labels() { return labelsOf(this); }, grants() { return st().convo.grants || []; } },
        methods: { end(grant) { assist.grants(grant.grantId); }, busy(grant) { return !!st().busy["grant:" + grant.grantId]; } },
        template: '<div v-if="grants.length" class="text-caption q-mt-xs" data-assist-grants><span class="m-muted">{{labels.toolGrants}}: </span>' +
            '<span v-for="grant in grants" :key="grant.grantId" class="q-mr-sm" :data-grant="grant.grantId">{{grant.title}}' +
                '<q-btn flat dense no-caps size="sm" class="q-ml-xs" :label="labels.toolGrantEnd" :aria-label="labels.toolGrantEnd + \' \' + grant.title" :loading="busy(grant)" data-assist-action="end-grant" @click="end(grant)"></q-btn></span></div>'
    };

    // History: the user's conversations, newest first, with search; one opens in the drawer.
    components["m-assist-history"] = {
        name: "mAssistHistory",
        computed: {
            labels() { return labelsOf(this); },
            history() { return st().history; },
            hasRecord() { return !!assist.pageRecord(); },
            filters() {
                const labels = this.labels;
                return [{ key: "all", label: labels.filterAll }, { key: "record", label: labels.thisRecord, disable: !this.hasRecord },
                    { key: "running", label: labels.filterRunning }, { key: "waiting", label: labels.filterWaiting }];
            }
        },
        methods: {
            search() { clearTimeout(this.timer); this.timer = setTimeout(() => assist.loadHistory(), 250); },
            setFilter(key) { this.history.filter = key; assist.loadHistory(); },
            more() { assist.loadHistory(true); },
            openOne(item) { if (this.history.editing) return; assist.load(item.conversationId, { pane: "chat" }).catch((err) => { st().error = err.errors; }); },
            // archive a conversation (what hears its end does then: a Dev AIDE session's worktree), or restore it
            archive(item, archived) {
                assist.call("archive", { conversationId: item.conversationId, archived }, "POST")
                    .then((json) => { item.statusId = json.statusId; }, (err) => { st().error = err.errors; });
            },
            // rename in the row: Enter keeps, Escape or leaving the field without a change drops it
            startRename(item) { this.history.editing = { conversationId: item.conversationId, title: item.title || "" }; },
            endRename(item, keep) {
                const editing = this.history.editing;
                this.history.editing = null;
                if (keep && editing && editing.conversationId === item.conversationId) assist.renameConversation(item, editing.title);
            },
            attach(item) { assist.attachConversation(item, !assist.onPageRecord(item)); },
            exportOne(item) { assist.exportConversation(item); },
            onRecord(item) { return assist.onPageRecord(item); },
            when(date) { return date ? new Date(date).toLocaleString() : ""; }
        },
        template:
            '<div class="m-assist-history column no-wrap" id="m-assist-history-pane">' +
                '<div class="q-pa-sm"><q-input v-model="history.search" dense outlined clearable :placeholder="labels.searchConversations" @update:model-value="search"><template v-slot:prepend><q-icon name="sym_o_search" size="xs"></q-icon></template></q-input>' +
                    '<div class="row q-gutter-xs q-mt-xs" data-assist-history-filters>' +
                        '<q-chip v-for="one in filters" :key="one.key" dense clickable :disable="one.disable" :outline="history.filter !== one.key" :color="history.filter === one.key ? \'primary\' : null"' +
                            ' :text-color="history.filter === one.key ? \'white\' : null" :data-assist-history-filter="one.key" @click="setFilter(one.key)">{{one.label}}</q-chip>' +
                    '</div></div>' +
                '<q-list class="col scroll" separator dense>' +
                    '<q-item v-if="!history.loading && !history.list.length"><q-item-section class="m-muted">{{labels.noConversations}}</q-item-section></q-item>' +
                    '<q-item v-for="item in history.list" :key="item.conversationId" clickable :data-conversation-id="item.conversationId" @click="openOne(item)">' +
                        '<q-item-section>' +
                            '<q-input v-if="history.editing && history.editing.conversationId === item.conversationId" v-model="history.editing.title" dense autofocus maxlength="200"' +
                                ' :aria-label="labels.rename" data-assist-history-rename @click.stop @keydown.enter.prevent="endRename(item, true)" @keydown.esc.prevent="endRename(item, false)" @blur="endRename(item, true)"></q-input>' +
                            '<q-item-label v-else lines="1">{{item.title || item.conversationId}}</q-item-label>' +
                            '<q-item-label caption>{{when(item.lastMessageDate || item.createdDate)}}{{item.statusId === \'AgcArchived\' ? \' · \' + labels.archived : \'\'}}' +
                                '<q-icon v-if="item.private" name="sym_o_lock" size="xs" class="q-ml-xs" :data-assist-history-private="item.conversationId"><q-tooltip>{{labels.private}}</q-tooltip></q-icon>' +
                                '<q-icon v-if="item.recordId" name="sym_o_link" size="xs" class="q-ml-xs" :data-assist-history-record="item.recordId"><q-tooltip>{{labels.aboutRecord}}</q-tooltip></q-icon></q-item-label></q-item-section>' +
                        '<q-item-section side><q-icon v-if="item.waiting" name="sym_o_pending_actions" color="warning" size="xs"></q-icon><q-spinner v-else-if="item.activeRunId" size="14px"></q-spinner></q-item-section>' +
                        '<q-item-section side><q-btn dense flat round size="xs" :icon="item.statusId === \'AgcArchived\' ? \'sym_o_unarchive\' : \'sym_o_archive\'" :aria-label="item.statusId === \'AgcArchived\' ? labels.restore : labels.archive" ' +
                            ':data-assist-archive="item.conversationId" @click.stop="archive(item, item.statusId !== \'AgcArchived\')"><q-tooltip>{{item.statusId === \'AgcArchived\' ? labels.restore : labels.archive}}</q-tooltip></q-btn></q-item-section>' +
                        '<q-item-section side><q-btn dense flat round size="xs" icon="sym_o_more_vert" :aria-label="labels.menu" :data-assist-history-menu="item.conversationId" @click.stop>' +
                            '<q-menu auto-close><q-list dense style="min-width: 200px">' +
                                '<q-item clickable data-assist-history-action="rename" @click="startRename(item)"><q-item-section>{{labels.rename}}</q-item-section></q-item>' +
                                '<q-item clickable :disable="!hasRecord && !onRecord(item)" data-assist-history-action="attach" @click="attach(item)"><q-item-section>{{onRecord(item) ? labels.detachRecord : labels.attachRecord}}</q-item-section></q-item>' +
                                '<q-item clickable data-assist-history-action="export" @click="exportOne(item)"><q-item-section>{{labels.exportMarkdown}}</q-item-section></q-item>' +
                            '</q-list></q-menu></q-btn></q-item-section>' +
                    '</q-item>' +
                    '<q-item v-if="history.hasMore"><q-item-section><q-btn flat dense no-caps :label="labels.showMore" :loading="history.loading" data-assist-history-more @click="more"></q-btn></q-item-section></q-item>' +
                '</q-list>' +
            '</div>'
    };

    // Tasks: what waits for the user, what runs, what failed and what was done lately, across every surface; Open shows it.
    components["m-assist-tasks"] = {
        name: "mAssistTasks",
        computed: {
            labels() { return labelsOf(this); },
            tasks() { return st().tasks || { waiting: [], running: [], failed: [], done: [] }; },
            groups() {
                const t = this.tasks;
                return [{ key: "waiting", label: this.labels.waiting, items: t.waiting || [] }, { key: "running", label: this.labels.running, items: t.running || [] },
                    { key: "watching", label: this.labels.watching, items: t.watching || [] }, { key: "failed", label: this.labels.failed, items: t.failed || [] }, { key: "done", label: this.labels.recentlyDone, items: t.done || [] }].filter((group) => group.items.length);
            }
        },
        methods: {
            openOne(item) {
                if (item.kind === "workerAnswer" && assist.workers) assist.workers.openAt(item.conversationId, item.taskId);
                else if (item.conversationId) assist.load(item.conversationId, { pane: "chat" }).catch((err) => { st().error = err.errors; });
            },
            // stops a run, or ends what an agent watches
            cancel(item) {
                const [call, params] = item.kind === "watch" ? ["stopWatch", { watchId: item.watchId }] : ["cancel", { runId: item.runId }];
                assist.call(call, params, "POST").then(() => assist.refreshTasks(), (err) => { st().error = err.errors; });
            }
        },
        template:
            '<div class="m-assist-tasks scroll" id="m-assist-tasks-pane">' +
                '<div v-if="!groups.length" class="q-pa-md m-muted">{{labels.nothingWaiting}}</div>' +
                '<template v-for="group in groups" :key="group.key">' +
                    '<q-item-label header class="q-pb-xs">{{group.label}}</q-item-label>' +
                    '<q-list dense separator>' +
                        '<q-item v-for="item in group.items" :key="(item.approvalId || item.questionId || item.handoffId || item.taskId || item.watchId || item.runId) + group.key" :data-assist-task="item.kind">' +
                            '<q-item-section><q-item-label lines="2">{{item.summary || item.conversationTitle || item.runId}}</q-item-label>' +
                                '<q-item-label caption lines="1">{{item.outside ? labels.outsideAgent : item.conversationTitle}}{{item.surface ? \' · \' + item.surface : \'\'}}{{item.errorText ? \' · \' + item.errorText : \'\'}}</q-item-label></q-item-section>' +
                            '<q-item-section side class="row no-wrap"><div class="row no-wrap">' +
                                '<q-btn v-if="!item.outside" flat dense no-caps size="sm" color="primary" :label="labels.open" @click="openOne(item)"></q-btn>' +
                                '<q-btn v-if="group.key === \'running\' || group.key === \'watching\'" flat dense no-caps size="sm" :label="labels.stop" :data-assist-action="item.kind === \'watch\' ? \'stop-watch\' : null" @click="cancel(item)"></q-btn></div></q-item-section>' +
                        '</q-item>' +
                    '</q-list>' +
                '</template>' +
            '</div>'
    };

    // Memory: whether Assist may remember what the user asks (always, or only for this conversation; what it remembers is
    // still used when off), the user's memories with Edit, Forget and Add, and the user's own lessons (a proposed one deleted).
    components["m-assist-memory"] = {
        name: "mAssistMemory",
        data() { return { adding: "", addDays: "", editing: null, editText: "", editDays: "" }; },
        computed: {
            labels() { return labelsOf(this); },
            pane() { return st().memoryPane; },
            gate() { return assist.memoryGate(); },
            conversationId() { return st().convo.conversationId; },
            onlyHere() { return this.gate.conversation !== null; },
            busy() { return !!st().busy.memory; }
        },
        mounted() { assist.loadMemory(); },
        methods: {
            setCreate(on) { assist.setMemory(on, this.onlyHere ? "conversation" : "always"); },
            // only this conversation: an override of the gate as it is now; off clears it (the preference again)
            setOnlyHere(on) { assist.setMemory(on ? this.gate.effective : null, "conversation"); },
            add() {
                if (!this.adding.trim()) return;
                assist.memoryOp("add", { text: this.adding, days: this.addDays }).then((ok) => { if (ok) { this.adding = ""; this.addDays = ""; } });
            },
            startEdit(memory) { this.editing = memory.memoryId; this.editText = memory.text; this.editDays = ""; },
            saveEdit(memory) { assist.memoryOp("edit", { memoryId: memory.memoryId, text: this.editText, days: this.editDays }).then((ok) => { if (ok) this.editing = null; }); },
            forget(memory) { assist.memoryOp("forget", { memoryId: memory.memoryId }); },
            deleteLesson(lesson) { assist.memoryOp("lessonDelete", { lessonId: lesson.lessonId }); },
            when(date) { return date ? new Date(date).toLocaleDateString() : ""; }
        },
        template:
            '<div class="m-assist-memory scroll q-pa-sm" id="m-assist-memory-pane">' +
                '<div class="text-subtitle2 q-mb-xs">{{labels.memory}}</div>' +
                '<div><q-toggle dense :model-value="gate.effective" :label="labels.remember" :disable="busy" id="m-assist-memory-create" data-assist-memory="create" @update:model-value="setCreate"></q-toggle></div>' +
                '<div class="q-mt-xs"><q-checkbox dense size="sm" :model-value="onlyHere" :label="labels.onlyConversation" :disable="busy || !conversationId" id="m-assist-memory-scope"' +
                    ' data-assist-memory="scope" @update:model-value="setOnlyHere"></q-checkbox></div>' +
                '<div class="text-caption m-muted q-my-xs">{{labels.memoryNote}}</div>' +
                '<div v-if="pane.error" class="text-caption text-negative q-mb-xs m-assist-pre" data-assist-memory-error>{{pane.error}}</div>' +
                '<div class="row no-wrap items-start q-gutter-x-xs q-mb-sm">' +
                    '<q-input v-model="adding" dense outlined class="col" maxlength="200" :placeholder="labels.memoryText" for="m-assist-memory-add" @keydown.enter.prevent="add"></q-input>' +
                    '<q-input v-model="addDays" dense outlined type="number" min="1" class="m-assist-days" :placeholder="labels.memoryDays" :aria-label="labels.memoryDays"></q-input>' +
                    '<q-btn unelevated dense no-caps color="primary" :label="labels.addMemory" :disable="!adding.trim() || busy" data-assist-action="memory-add" @click="add"></q-btn>' +
                '</div>' +
                '<q-list dense separator bordered class="q-mb-md">' +
                    '<q-item v-if="!pane.loading && !pane.memories.length"><q-item-section class="m-muted">{{labels.noMemories}}</q-item-section></q-item>' +
                    '<q-item v-for="memory in pane.memories" :key="memory.memoryId" :data-assist-memory-id="memory.memoryId">' +
                        '<q-item-section v-if="editing === memory.memoryId">' +
                            '<q-input v-model="editText" dense outlined autogrow maxlength="200" data-assist-memory-text @keydown.enter.prevent="saveEdit(memory)"></q-input>' +
                            '<div class="row no-wrap items-center q-gutter-xs q-mt-xs"><q-input v-model="editDays" dense outlined type="number" min="1" class="m-assist-days" :placeholder="labels.memoryDays" :aria-label="labels.memoryDays"></q-input>' +
                                '<q-space></q-space><q-btn flat dense no-caps :label="labels.cancel" @click="editing = null"></q-btn>' +
                                '<q-btn unelevated dense no-caps color="primary" :label="labels.save" :disable="!editText.trim() || busy" data-assist-action="memory-save" @click="saveEdit(memory)"></q-btn></div>' +
                        '</q-item-section>' +
                        '<template v-else>' +
                            '<q-item-section><q-item-label class="m-assist-pre">{{memory.text}}</q-item-label>' +
                                '<q-item-label caption>{{when(memory.createdDate)}}<span v-if="memory.thruDate"> · {{labels.until}} {{when(memory.thruDate)}}</span></q-item-label></q-item-section>' +
                            '<q-item-section side><div class="row no-wrap">' +
                                '<q-btn flat round dense size="sm" icon="sym_o_edit" :aria-label="labels.edit" data-assist-action="memory-edit" @click="startEdit(memory)"></q-btn>' +
                                '<q-btn flat round dense size="sm" icon="sym_o_delete" :aria-label="labels.forget" :disable="busy" data-assist-action="memory-forget" @click="forget(memory)"><q-tooltip>{{labels.forget}}</q-tooltip></q-btn>' +
                            '</div></q-item-section>' +
                        '</template>' +
                    '</q-item>' +
                '</q-list>' +
                '<div class="text-subtitle2 q-mb-xs">{{labels.lessons}}</div>' +
                '<q-list dense separator bordered>' +
                    '<q-item v-if="!pane.loading && !pane.lessons.length"><q-item-section class="m-muted">{{labels.noLessons}}</q-item-section></q-item>' +
                    '<q-item v-for="lesson in pane.lessons" :key="lesson.lessonId" :data-assist-lesson-id="lesson.lessonId" :data-status="lesson.status">' +
                        '<q-item-section><q-item-label class="m-assist-pre">{{lesson.text}}</q-item-label><q-item-label caption>{{lesson.anchor}} · {{lesson.status}}</q-item-label></q-item-section>' +
                        '<q-item-section v-if="lesson.status === \'proposed\'" side><q-btn flat dense no-caps size="sm" color="negative" :label="labels.deleteLesson" :disable="busy"' +
                            ' data-assist-action="lesson-delete" @click="deleteLesson(lesson)"></q-btn></q-item-section>' +
                    '</q-item>' +
                '</q-list>' +
            '</div>'
    };

    // Settings: what the user turns off for agents (GET and POST settings; docs/ai/Assist.md). General has the memory gate and
    // other sites in canvases; Tools, Permissions and Authorizations each a filter, its count and Turn all on or off for the
    // rows the filter shows, and a toggle a row. A locked row (AgentUse) and a deny are read-only; an authorization shows its
    // members. A change shows at once and goes back with the reason when the server refuses it.
    components["m-assist-settings"] = {
        name: "mAssistSettings",
        // nameDraft: the name field while it is being edited (null: the saved name shows)
        data() { return { expanded: {}, nameDraft: null }; },
        computed: {
            labels() { return labelsOf(this); },
            st() { return st().settings; },
            data() { return this.st.data || {}; },
            narrow() { return this.$q.screen.lt.sm; },
            busy() { return !!st().busy.settings; },
            tab: { get() { return this.st.tab; }, set(value) { this.st.tab = value; } },
            lists() {
                const labels = this.labels;
                return [{ name: "tools", label: labels.settingsTools }, { name: "permissions", label: labels.settingsPermissions },
                    { name: "authorizations", label: labels.settingsAuthorizations }];
            },
            isList() { return !!assist.SETTINGS_LISTS[this.tab]; },
            rows() { return this.isList ? assist.settingsFilter(this.tab, this.data[this.tab] || [], this.st.filter[this.tab]) : []; },
            counts() { return assist.settingsCounts(this.rows); },
            countText() { return this.labels.settingsCount.replace("{on}", this.counts.on).replace("{off}", this.counts.off); },
            memoryOn() { return assist.featureOn("memory"); },
            memory() { return assist.memoryGate(); },
            canvasOn() { return assist.featureOn("canvas"); },
            nameInfo() { return (this.data.general && this.data.general.name) || null; },
            nameValue() { return this.nameDraft !== null ? this.nameDraft : (this.nameInfo && this.nameInfo.value) || ""; },
            turnsInfo() { return (this.data.general && this.data.general.turns) || null; },
            // Default (the agent's), then the choices; a value set another way is kept in the list
            turnsOptions() {
                const info = this.turnsInfo;
                if (!info) return [];
                const values = (info.choices || []).slice();
                if (info.value && values.indexOf(info.value) < 0) values.push(info.value);
                values.sort((a, b) => a - b);
                return [{ value: 0, label: this.labels.settingsTurnsDefault.replace("{n}", info.default) }]
                    .concat(values.map((value) => ({ value: value, label: String(value) })));
            },
            screensInfo() { return (this.data.general && this.data.general.screens) || null; },
            screensOptions() {
                const names = { text: this.labels.settingsScreensText, page: this.labels.settingsScreensPage, auto: this.labels.settingsScreensAuto };
                return ((this.screensInfo && this.screensInfo.choices) || []).map((value) => ({ value, label: names[value] || value }));
            },
            canvasExternal() { return !!(this.data.general ? this.data.general.canvasExternal : assist.features().canvasExternal); },
            surfaces() { const names = { drawer: this.labels.settingsSurfaceDrawer, tui: this.labels.settingsSurfaceTui };
                return ((this.data.general && this.data.general.surfaces) || []).map((surface) => names[surface] || surface).join(", "); }
        },
        methods: {
            setOpen(open) { this.st.open = !!open; },
            close() { this.st.open = false; },
            offCount(list) { return assist.settingsCounts(this.data[list] || []).off; },
            id(row) { return assist.settingsId(this.tab, row); },
            editable(row) { return assist.settingsEditable(row); },
            toggle(row, on) { if (this.editable(row)) assist.setSettings(this.tab, [this.id(row)], on); },
            all(on) {
                const ids = assist.settingsBulkIds(this.tab, this.rows, on);
                if (ids.length) assist.setSettings(this.tab, ids, on);
            },
            setFilter(text) { this.st.filter[this.tab] = text || ""; },
            expand(row) { const id = this.id(row); this.expanded = Object.assign({}, this.expanded, { [id]: !this.expanded[id] }); },
            title(row) { return this.tab === "tools" ? row.name : row.description || this.id(row); },
            caption(row) {
                if (this.tab === "tools") return [row.kind, row.classification].filter(Boolean).join(" · ") + (row.description ? " — " + row.description : "");
                const groups = (row.groups || []).map((group) => group.description || group.userGroupId).join(", ");
                const parts = [this.tab === "permissions" && row.description ? row.id : ""];
                if (row.bundle && row.bundle.description) parts.push(row.bundle.description);
                if (groups) parts.push(this.labels.settingsFrom + " " + groups);
                return parts.filter(Boolean).join(" · ");
            },
            setMemory(on) { assist.setMemory(on, "always"); },
            setCanvasExternal(on) { assist.setCanvasExternal(on); },
            setTurns(value) { assist.setTurns(value); },
            setScreens(value) { assist.setScreens(value); },
            editName(text) { this.nameDraft = text || ""; st().settings.nameError = ""; },
            // saved when it is left or Enter is pressed, if it changed
            saveName() {
                if (this.nameDraft === null) return;
                const saved = (this.nameInfo && this.nameInfo.value) || "";
                if (this.nameDraft.trim() === saved) { this.nameDraft = null; return; }
                assist.setName(this.nameDraft).then((ok) => { if (ok) this.nameDraft = null; });
            }
        },
        template:
            '<q-dialog :model-value="st.open" @update:model-value="setOpen" :maximized="narrow" id="m-assist-settings" data-assist-self="assist">' +
                '<q-card class="m-assist-settings column no-wrap" :style="narrow ? \'\' : \'width:960px;max-width:96vw;height:85vh;\'">' +
                    '<div class="row items-center no-wrap q-px-md q-py-sm"><div class="text-h6">{{labels.settingsTitle}}</div><q-space></q-space>' +
                        '<q-btn flat round dense icon="sym_o_close" id="m-assist-settings-close" :aria-label="labels.close" @click="close"></q-btn></div>' +
                    '<div class="q-px-md q-pb-xs text-caption m-muted" id="m-assist-settings-note">{{labels.settingsNote}}</div>' +
                    '<div v-if="st.error" class="q-px-md q-pb-xs text-caption text-negative m-assist-pre" id="m-assist-settings-error">{{st.error}}</div>' +
                    '<q-separator></q-separator>' +
                    '<div class="col no-wrap" :class="narrow ? \'column\' : \'row\'" style="min-height:0;">' +
                        '<q-tabs v-model="tab" :vertical="!narrow" dense no-caps align="left" active-color="primary" indicator-color="primary" id="m-assist-settings-tabs"' +
                            ' :class="narrow ? \'\' : \'m-assist-settings-tabs\'" :style="narrow ? \'\' : \'min-width:180px;\'">' +
                            '<q-tab name="general" id="m-assist-settings-tab-general" :label="labels.settingsGeneral"></q-tab>' +
                            '<q-tab v-for="list in lists" :key="list.name" :name="list.name" :id="\'m-assist-settings-tab-\' + list.name" :label="list.label">' +
                                '<q-badge v-if="offCount(list.name)" color="warning" text-color="dark" floating>{{offCount(list.name)}}</q-badge></q-tab>' +
                        '</q-tabs>' +
                        '<q-separator :vertical="!narrow"></q-separator>' +
                        '<div class="col column no-wrap q-pa-sm" style="min-height:0;min-width:0;">' +
                            '<div v-if="st.loading && !st.data" class="q-pa-md m-muted row items-center"><q-spinner-dots size="18px" class="q-mr-xs"></q-spinner-dots>{{labels.loading}}</div>' +
                            '<div v-else-if="!isList" class="q-pa-sm" id="m-assist-settings-general">' +
                                '<div v-if="nameInfo" class="q-mb-md" style="max-width:360px;">' +
                                    '<q-input dense outlined :model-value="nameValue" @update:model-value="editName" @blur="saveName" @keydown.enter.prevent="saveName"' +
                                        ' :label="labels.settingsName" :placeholder="nameInfo.default" maxlength="32" for="m-assist-settings-name"' +
                                        ' :error="!!st.nameError" :error-message="st.nameError"></q-input>' +
                                    '<div class="text-caption m-muted">{{labels.settingsNameNote}}</div></div>' +
                                '<div v-if="turnsInfo" class="q-mb-md" style="max-width:360px;">' +
                                    '<q-select dense outlined emit-value map-options :model-value="turnsInfo.value || 0" :options="turnsOptions" :disable="busy"' +
                                        ' :label="labels.settingsTurns" id="m-assist-settings-turns" @update:model-value="setTurns"' +
                                        ' :error="!!st.turnsError" :error-message="st.turnsError"></q-select>' +
                                    '<div class="text-caption m-muted">{{labels.settingsTurnsNote}}</div></div>' +
                                '<div v-if="screensInfo" class="q-mb-md" style="max-width:360px;">' +
                                    '<q-select dense outlined emit-value map-options :model-value="screensInfo.value" :options="screensOptions" :disable="busy"' +
                                        ' :label="labels.settingsScreens" id="m-assist-settings-screens" @update:model-value="setScreens"' +
                                        ' :error="!!st.screensError" :error-message="st.screensError"></q-select>' +
                                    '<div class="text-caption m-muted">{{labels.settingsScreensNote}}</div></div>' +
                                '<div v-if="memoryOn"><q-toggle :model-value="memory.preference" :label="labels.remember" id="m-assist-settings-memory" @update:model-value="setMemory"></q-toggle></div>' +
                                '<div class="text-caption m-muted q-ml-xl q-mb-sm">{{labels.memoryNote}}</div>' +
                                '<div v-if="canvasOn"><q-toggle :model-value="canvasExternal" :label="labels.settingsCanvasExternal" id="m-assist-settings-canvas-external" @update:model-value="setCanvasExternal"></q-toggle></div>' +
                                '<div v-if="surfaces" class="text-caption q-mt-md" id="m-assist-settings-surfaces">{{labels.settingsAppliesTo}}: {{surfaces}}</div>' +
                            '</div>' +
                            '<template v-else>' +
                                '<div class="row items-center no-wrap q-gutter-x-sm q-mb-xs">' +
                                    '<q-input :model-value="st.filter[tab]" @update:model-value="setFilter" dense outlined clearable class="col" :placeholder="labels.settingsFilter" :aria-label="labels.settingsFilter" for="m-assist-settings-filter">' +
                                        '<template v-slot:prepend><q-icon name="sym_o_filter_list" size="xs"></q-icon></template></q-input>' +
                                    '<div class="text-caption m-muted" id="m-assist-settings-count" :data-on="counts.on" :data-off="counts.off">{{countText}}</div>' +
                                '</div>' +
                                '<div class="row q-gutter-x-xs q-mb-xs">' +
                                    '<q-btn flat dense no-caps size="sm" color="primary" id="m-assist-settings-all-on" :label="labels.settingsAllOn" :disable="busy || !rows.length" @click="all(true)"></q-btn>' +
                                    '<q-btn flat dense no-caps size="sm" color="primary" id="m-assist-settings-all-off" :label="labels.settingsAllOff" :disable="busy || !rows.length" @click="all(false)"></q-btn>' +
                                '</div>' +
                                '<q-list dense separator bordered class="col scroll" id="m-assist-settings-list" :data-list="tab">' +
                                    '<q-item v-if="!rows.length"><q-item-section class="m-muted">{{labels.settingsEmpty}}</q-item-section></q-item>' +
                                    '<template v-for="row in rows" :key="id(row)">' +
                                        '<q-item :data-assist-setting="id(row)" :data-on="row.on !== false ? \'true\' : \'false\'" :data-locked="row.locked ? \'true\' : undefined" :data-deny="row.deny ? \'true\' : undefined">' +
                                            '<q-item-section side><q-toggle dense :model-value="row.on !== false" :disable="!editable(row)" :aria-label="title(row)" @update:model-value="toggle(row, $event)"></q-toggle></q-item-section>' +
                                            '<q-item-section><q-item-label lines="1">{{title(row)}}</q-item-label>' +
                                                '<q-item-label v-if="caption(row)" caption lines="2">{{caption(row)}}</q-item-label>' +
                                                '<q-item-label v-if="row.why" caption class="text-italic" data-assist-setting-why>' +
                                                    '<q-icon v-if="row.locked" name="sym_o_lock" size="xs" class="q-mr-xs" :aria-label="labels.settingsLocked"></q-icon>' +
                                                    '<q-icon v-else-if="row.deny" name="sym_o_block" size="xs" class="q-mr-xs" :aria-label="labels.settingsDeny"></q-icon>{{row.why}}</q-item-label></q-item-section>' +
                                            '<q-item-section v-if="tab === \'authorizations\' && (row.members || []).length" side>' +
                                                '<q-btn flat round dense size="sm" :icon="expanded[id(row)] ? \'sym_o_expand_less\' : \'sym_o_expand_more\'" :aria-label="labels.settingsMembers"' +
                                                    ' :aria-expanded="expanded[id(row)] ? \'true\' : \'false\'" data-assist-action="settings-members" @click="expand(row)"></q-btn></q-item-section>' +
                                        '</q-item>' +
                                        '<q-item v-if="expanded[id(row)]" dense class="q-pl-xl" :data-assist-setting-members="id(row)">' +
                                            '<q-item-section><q-item-label caption>{{labels.settingsMembers}}</q-item-label>' +
                                                '<q-item-label v-for="(member, at) in row.members" :key="at" caption class="m-assist-pre">{{member.artifactType}} {{member.artifactName}}{{member.pattern ? \' (\' + labels.settingsPattern + \')\' : \'\'}}</q-item-label></q-item-section>' +
                                        '</q-item>' +
                                    '</template>' +
                                '</q-list>' +
                            '</template>' +
                        '</div>' +
                    '</div>' +
                '</q-card>' +
            '</q-dialog>'
    };

    // My skills: the user's own personal skills; one opens in the skill editor, Retire, and Share for review (a site copy an
    // admin reviews).
    components["m-assist-skills"] = {
        name: "mAssistSkills",
        computed: { labels() { return labelsOf(this); }, pane() { return st().skillsPane; } },
        methods: {
            open(skill) { assist.openSkill(skill); },
            op(op, skill) { assist.skillOp(op, skill); },
            busy(skill) { return !!st().busy["skill:" + skill.skillId]; }
        },
        template:
            '<div class="m-assist-skills scroll q-pa-sm" id="m-assist-skills-pane">' +
                '<div class="text-subtitle2 q-mb-xs">{{labels.mySkills}}</div>' +
                '<div v-if="pane.error" class="text-caption text-negative q-mb-xs m-assist-pre">{{pane.error}}</div>' +
                '<q-list dense separator bordered>' +
                    '<q-item v-if="!pane.loading && !pane.list.length"><q-item-section class="m-muted">{{labels.noSkills}}</q-item-section></q-item>' +
                    '<q-item v-for="skill in pane.list" :key="skill.skillId" clickable :data-assist-skill="skill.name" :data-status="skill.status" @click="open(skill)">' +
                        '<q-item-section><q-item-label lines="1">{{skill.title || skill.name}}</q-item-label><q-item-label v-if="skill.description" caption lines="2">{{skill.description}}</q-item-label>' +
                            '<q-item-label caption>{{skill.name}} · {{skill.status}}<span v-if="skill.provenance === \'learned\'"> · {{labels.learned}}</span><span v-if="skill.shared"> · {{labels.shared}}</span></q-item-label></q-item-section>' +
                        '<q-item-section side><div class="row no-wrap">' +
                            '<q-btn v-if="skill.status !== \'retired\' && !skill.shared" flat dense no-caps size="sm" :label="labels.share" :loading="busy(skill)" data-assist-action="skill-share" @click.stop="op(\'share\', skill)"></q-btn>' +
                            '<q-btn v-if="skill.status !== \'retired\'" flat dense no-caps size="sm" color="negative" :label="labels.retire" :disable="busy(skill)" data-assist-action="skill-retire" @click.stop="op(\'retire\', skill)"></q-btn>' +
                        '</div></q-item-section>' +
                    '</q-item>' +
                '</q-list>' +
            '</div>'
    };

    // The skill editor: a skill's Markdown (its front matter first), from My skills or drafted from a completed run (Save as
    // skill), saved with POST skill op=save; the server's problems with the front matter are shown under it.
    components["m-assist-skill-editor"] = {
        name: "mAssistSkillEditor",
        computed: { labels() { return labelsOf(this); }, editor() { return st().skillEditor || { markdown: "" }; } },
        methods: {
            back() { const to = this.editor.back || "chat"; st().skillEditor = null; st().pane = to; if (to === "skills") assist.loadSkills(); },
            save() { assist.saveSkill(); }
        },
        template:
            '<div class="m-assist-skill-editor column no-wrap q-pa-sm" id="m-assist-skill-editor" :data-skill-id="editor.skillId || undefined">' +
                '<div class="row items-center no-wrap q-mb-xs"><q-btn flat dense no-caps icon="sym_o_arrow_back" :label="labels.back" data-assist-action="skill-back" @click="back"></q-btn>' +
                    '<q-space></q-space><div class="text-subtitle2 ellipsis">{{editor.title || labels.skill}}</div></div>' +
                '<div v-if="editor.loading" class="q-pa-md m-muted row items-center"><q-spinner-dots size="18px" class="q-mr-xs"></q-spinner-dots>{{editor.runId ? labels.drafting : labels.loading}}</div>' +
                '<template v-else>' +
                    '<q-input v-model="editor.markdown" type="textarea" outlined dense class="m-assist-skill-text" input-class="m-assist-skill-input" for="m-assist-skill-markdown"></q-input>' +
                    '<div v-if="editor.errors" class="text-caption text-negative q-mt-xs m-assist-pre" data-assist-skill-errors>{{editor.errors}}</div>' +
                    '<div v-if="editor.saved" class="text-caption text-positive q-mt-xs" data-assist-skill-saved>{{labels.skillSaved}}: {{editor.saved.name}}{{editor.saved.versionNum ? \' v\' + editor.saved.versionNum : \'\'}}</div>' +
                    '<div class="row q-gutter-xs q-mt-xs"><q-btn unelevated dense no-caps color="primary" :label="labels.save" :loading="editor.saving" :disable="!editor.markdown.trim()"' +
                        ' id="m-assist-skill-save" data-assist-action="skill-save" @click="save"></q-btn></div>' +
                '</template>' +
            '</div>'
    };

    // Before WebrootVue.qvt.js its registry takes them; after it they are registered late on the running application.
    const qvt = moqui.qvt;
    if (qvt && qvt.registerLate) Object.keys(components).forEach((name) => qvt.registerLate(name, components[name]));
    else {
        const registry = moqui.qvtComponents = moqui.qvtComponents || {};
        Object.keys(components).forEach((name) => { registry[name] = components[name]; });
    }
    assist.components = components;

    if (typeof module !== "undefined" && module.exports) module.exports = assist;
})(globalThis);
