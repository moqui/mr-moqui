// The members of Moqui Java's ec API as a ported script calls them (docs/dev/JS-Core-API.md): the context stack, the
// method and property forms of a getter, the message lists. The Rust tests of each member are in
// crates/moqui-core/src/script/runtime/java_api_tests.rs; this spec is the same idioms through a real server context.
spec({});

// A spec reads a context name through the stack: bare names are a script's, not a spec's. The calls are in `when`,
// as every statement of a `then` is a condition.
let seen = {};
feature("ec.context is the context stack, with Java's Map and frame methods", {
    when() {
        ec.context.put("ecApiName", "Ada");
        seen.put = context.ecApiName;
        seen.has = ec.context.containsKey("ecApiName") && ec.context.keySet().includes("ecApiName");
        ec.context.push({ ecApiPushed: 7 });
        context.ecApiName = "above";
        seen.pushed = ec.context.get("ecApiPushed") === 7 && ec.context.get("ecApiName") === "above";
        seen.popped = ec.context.pop();
        seen.after = ec.context.get("ecApiName") === "Ada" && !ec.context.containsKey("ecApiPushed");
        seen.removed = ec.context.remove("ecApiName");
    },
    then() {
        ec.context === context && ec.getContext() === context;
        seen.put === "Ada" && seen.has && seen.pushed && seen.after && seen.removed === "Ada";
        seen.popped.ecApiPushed === 7 && seen.popped.ecApiName === "above";
        typeof ec.context.size() === "number" && typeof ec.context.getSharedMap() === "object";
    }
});

feature("a getter has its method form and a get method its property form", {
    expect() {
        ec.getUser() === ec.user && ec.getMessage() === ec.message && ec.getEntity() === ec.entity;
        ec.user.getUserId() === ec.user.userId && ec.user.getUsername() === ec.user.username;
        ec.factory.getMoquiVersion() === ec.factory.moquiVersion;
        ec.entity.getConditionFactory() === ec.entity.conditionFactory;
    }
});

feature("ec.message lists are arrays", {
    allowMessageErrors: true,
    when() {
        seen = { before: ec.message.errors.length };
        ec.message.addError("EcApi error");
        ec.message.addPublic("EcApi public", "warning");
        seen.errors = ec.message.getErrors().length;
        seen.messages = ec.message.messages.includes("EcApi public") && ec.message.publicMessages.includes("EcApi public");
        seen.infos = ec.message.messageInfos.some((info) => info.message === "EcApi public" && info.typeString === "warning");
        seen.text = ec.message.getMessagesString().includes("EcApi public\n");
        ec.message.clearAll();
    },
    then() {
        seen.errors === seen.before + 1 && seen.messages && seen.infos && seen.text;
        ec.message.errors.length === 0 && ec.message.messages.length === 0;
    }
});

feature("a reCAPTCHA token is not verified with neither key set, and is refused with the site key alone; a page is told whether both are set", {
    allowMessageErrors: true,
    when() {
        seen = {};
        login("john.doe");
        const verify = () => {
            ec.service.sync().name("org.moqui.ext.GoogleServices.verify#ReCaptcha").parameters({ reCaptchaToken: "token" }).disableAuthz().call();
            const errors = ec.message.getErrorsString();
            ec.message.clearErrors();
            return errors;
        };
        const keysSet = () => ec.service.sync().name("org.moqui.ext.GoogleServices.get#ReCaptchaStatus").disableAuthz().call().keysSet;
        seen.neither = verify();
        ec.user.setPreference("reCAPTCHA.site.key", "site");
        seen.siteAlone = verify();
        seen.siteSet = keysSet();
        ec.user.setPreference("reCAPTCHA.secret.key", "secret");
        seen.bothSet = keysSet();
        ec.user.setPreference("reCAPTCHA.secret.key", null);
        ec.user.setPreference("reCAPTCHA.site.key", null);
        ec.message.clearAll();
    },
    then() {
        !seen.neither;
        seen.siteAlone.includes("Could not verify reCAPTCHA token");
        seen.siteSet === false;
        seen.bothSet === true;
    }
});

feature("the user's currency, notification messages and anonymous login", {
    when() {
        seen = {};
        login("john.doe");
        seen.before = ec.user.currencyUomId;
        ec.user.setCurrencyUomId("EUR");
        seen.set = ec.user.getCurrencyUomId();
        ec.user.setCurrencyUomId(seen.before);
        seen.notices = ec.getNotificationMessages(null);
        seen.anonymousWithUser = ec.user.loginAnonymousIfNoUser();
        seen.badKey = ec.user.loginUserKey("not-a-login-key");
        ec.message.clearErrors();
    },
    then() {
        seen.set === "EUR" && ec.user.currencyUomId === seen.before;
        Array.isArray(seen.notices);
        seen.anonymousWithUser === false && seen.badKey === false;
    },
    cleanup() { logout(); }
});

feature("the cache, artifact stack and logger members of Java's facades", {
    when() {
        seen = {};
        const cache = ec.cache.getCache("EcApi.spec");
        cache.clear();
        seen.cache = cache.putIfAbsent("a", 1) && cache.getAndPut("a", 2) === 1 && cache.keySet().join() === "a"
            && cache.size() === 1 && ec.cache.getCacheNames().includes("EcApi.spec");
        ec.cache.clearCachesByPrefix("EcApi.");
        seen.cleared = cache.size() === 0;
        const depth = ec.artifactExecution.getStack().length;
        ec.artifactExecution.push("EcApi.spec.Frame", "AT_OTHER", "AUTHZA_VIEW", false);
        seen.top = ec.artifactExecution.peek().name;
        ec.artifactExecution.pop();
        seen.popped = ec.artifactExecution.stack.length === depth;
        ec.logger.log(ec.logger.INFO_INT, "EcApi spec logged at INFO_INT");
    },
    then() {
        seen.cache && seen.cleared;
        seen.top === "EcApi.spec.Frame" && seen.popped;
        ec.logger.WARN_INT === 300 && ec.logger.logEnabled("error") === true;
        ec.factory.entity === ec.entity && typeof ec.factory.getComponentBaseLocations().framework === "string";
    }
});

feature("entity values chain, lists change in place and conditions join, as in Java", {
    when() {
        seen = {};
        const cf = ec.entity.conditionFactory;
        const authzOff = ec.artifactExecution.disableAuthz();
        const began = ec.transaction.begin(null);
        try {
            ec.entity.makeValue("moqui.basic.EnumerationType").setAll({ enumTypeId: "EcApiType", description: "EcApi" }).store();
            for (const [id, n] of [["EcApiB", 2], ["EcApiA", 1], ["EcApiC", 3]])
                ec.entity.makeValue("moqui.basic.Enumeration").setAll({ enumId: id, enumTypeId: "EcApiType" }).set("sequenceNum", n).create();
            const find = () => ec.entity.find("moqui.basic.Enumeration").condition("enumTypeId", "EcApiType");
            const ids = (list) => Array.from(list, (row) => row.enumId).join();
            const list = find().orderBy(["enumId"]).list();
            seen.ordered = ids(list.orderByFields(["-sequenceNum"])) === "EcApiC,EcApiB,EcApiA";
            seen.filtered = ids(list.filterByAnd({ sequenceNum: 2 })) === "EcApiB" && list.length === 1;
            const either = cf.makeCondition(cf.makeCondition("enumId", "equals", "EcApiA"), "or", cf.makeCondition("enumId", "equals", "EcApiC"));
            seen.joined = ids(find().condition(either).orderBy("enumId").list()) === "EcApiA,EcApiC";
            seen.one = ec.entity.fastFindOne("moqui.basic.Enumeration", false, true, "EcApiB").sequenceNum === 2;
            const value = find().condition("enumId", "EcApiA").one();
            value.description = "changed";
            seen.modified = value.isFieldModified("description") && value.getOriginalDbValue("description") == null
                && value.containsPrimaryKey() && value.getPrimaryKeysString() === "EcApiA";
        } finally {
            ec.transaction.rollback(began, "EcApi spec leaves no rows", null);
        }
        seen.gone = ec.entity.find("moqui.basic.EnumerationType").condition("enumTypeId", "EcApiType").one() == null;
        if (!authzOff) ec.artifactExecution.enableAuthz();
    },
    then() {
        seen.ordered && seen.filtered && seen.joined && seen.one && seen.modified;
        seen.gone;
    }
});

feature("a resource reference has its methods in the next action block, in a service and on a worker, and a map is as it was given", {
    when() {
        login("john.doe");
        const READ = "org.moqui.ecapitest.EcApiTestServices.read#Reference";
        const fileReference = ec.resource.getLocationReference("component://framework/test/MoquiConf.xml");
        const settings = { name: "x", count: 2, on: true, none: null, nested: { list: [{ a: 1 }, "b"], of: "c" }, __kind: "d" };
        const out = ec.service.sync().name(READ).parameters({ fileReference, settings }).call();
        const later = ec.service.async().name(READ).parameters({ fileReference }).callFuture().get();
        seen = {
            read: out.fileName + " " + out.firstText, later: later.fileName + " " + later.firstText,
            back: out.fileReference.getFileName() + " " + out.fileReference.isFile() + " " + later.fileReference.getExists(),
            json: JSON.parse(JSON.stringify(out.fileReference)), settings: JSON.stringify(out.settings) === JSON.stringify(settings)
        };
    },
    then() {
        seen.read === "MoquiConf.xml <?xml" && seen.later === seen.read;
        seen.back === "MoquiConf.xml true true";
        seen.json.fileName === "MoquiConf.xml" && !Object.keys(seen.json).some((name) => name.startsWith("__"));
        seen.settings;
    },
    cleanup() { logout(); }
});

feature("a direct-only notification goes to its named users alone, never to a subscriber of the whole topic", {
    when() {
        seen = {};
        const authzOff = ec.artifactExecution.disableAuthz();
        const began = ec.transaction.begin(null);
        try {
            // john.doe subscribes to every message of the topic, as a Tools user can
            ec.entity.makeValue("moqui.security.user.NotificationTopicUser")
                .setAll({ topic: "EcApiDirectOnly", userId: "EX_JOHN_DOE", allNotifications: "Y" }).create();
            const sent = (direct) => {
                const note = ec.makeNotificationMessage().topic("EcApiDirectOnly").userId("EC_API_NAMED")
                    .message({ n: 1 }).title("Named").persistOnSend(false);
                if (direct !== undefined) direct === null ? note.directOnly() : note.directOnly(direct);
                return note.send().getNotifyUserIds().slice().sort().join();
            };
            seen.open = sent(undefined);
            seen.direct = sent(null);
            seen.directFalse = sent(false);
        } finally {
            ec.transaction.rollback(began, "EcApi spec leaves no rows", null);
        }
        if (!authzOff) ec.artifactExecution.enableAuthz();
    },
    then() {
        seen.open === "EC_API_NAMED,EX_JOHN_DOE";
        seen.direct === "EC_API_NAMED";
        seen.directFalse === "EC_API_NAMED,EX_JOHN_DOE";
    }
});

feature("a notification's email links its page by the server's own address, one slash after the host; a whole address stays", {
    when() {
        login("john.doe");
        const authzOff = ec.artifactExecution.disableAuthz();
        const mail = (link, webHostName) => ec.screen.makeRender().rootScreen("component://framework/screen/NotificationEmail.xml")
            .renderMode("text").parameters({ topic: "EcApiMail", title: "Mail", sentDate: 0, link, webHostName }).render()
            .split("\n").filter(line => line.includes("/apps/"));
        try {
            return withConf("webapp-list/webapp[webroot]@http-host", "erp.example.com", () => ({
                page: mail("/apps/my?a=1&b=2"),
                named: mail("/apps/my", "mail.example.com"),
                whole: mail("https://shop.example.com/apps/my", "mail.example.com")
            }));
        } finally {
            if (!authzOff) ec.artifactExecution.enableAuthz();
        }
    },
    then({ page, named, whole }) {
        page.length === 1 && /^https?:\/\/erp\.example\.com(:\d+)?\/apps\/my\?a=1&b=2$/.test(page[0]);
        named == ["https://mail.example.com/apps/my"];
        whole == ["https://shop.example.com/apps/my"];
    }
});

feature("a notification's email and the daily digest name the topic in the language of who gets them", {
    when() {
        login("john.doe");
        const id = "EC_API_NOTED", topic = "EcApiTopic", description = "Spec topic", capture = ec.factory.getTool("MailCapture");
        const authzOff = ec.artifactExecution.disableAuthz();
        const make = (entity, fields) => ec.entity.makeValue(entity).setAll(fields).createOrUpdate();
        const template = () => ec.entity.find("moqui.basic.email.EmailTemplate").condition("emailTemplateId", "NOTIFICATION_DIGEST").one();
        const { fromAddress } = template();
        const drop = () => {
            for (const [entity, by] of [["moqui.security.user.NotificationMessageUser", { userId: id }], ["moqui.security.user.NotificationMessage", { topic }],
                ["moqui.security.user.NotificationTopic", { topic }], ["moqui.basic.LocalizedMessage", { original: description }], ["moqui.basic.email.EmailMessage", { toUserId: id }],
                ["moqui.security.UserAccount", { userId: id }]])
                ec.entity.find(entity).condition(by).deleteAll();
        };
        try {
            make("moqui.basic.LocalizedMessage", { original: description, locale: "xx", localized: "xx topic" });
            make("moqui.security.UserAccount", { userId: id, username: "ecapi.noted", emailAddress: "ecapi.noted@example.com", locale: "xx" });
            make("moqui.security.user.NotificationTopic", { topic, description });
            make("moqui.security.user.NotificationMessage", { notificationMessageId: id, topic, titleText: "Spec note", sentDate: ec.user.nowTimestamp });
            make("moqui.security.user.NotificationMessageUser", { notificationMessageId: id, userId: id });
            const mail = (toUserId) => ec.screen.makeRender().rootScreen("component://framework/screen/NotificationEmail.xml").renderMode("text")
                .parameters({ topic, topicDescription: description, title: "Mail", sentDate: 0, toUserId }).render().trim().split("\n")[0];
            const out = { reader: mail(id), other: mail("EX_JOHN_DOE") };
            template().set("fromAddress", "notes@example.com").update();
            ec.user.logoutUser();
            capture.enable();
            capture.clear();
            call("org.moqui.ui.NotificationServices.send#UserNotificationDigest", { userId: id, notificationMessageIdList: [id], ignoreHour: true });
            out.digest = Array.from(capture.getMessages()).map((sent) => String(sent.bodyText)).join("");
            return out;
        } finally {
            template().set("fromAddress", fromAddress).update();
            ec.user.setLocale(null);
            ec.user.setTimeZone(null);
            capture.reset();
            drop();
            if (!authzOff) ec.artifactExecution.enableAuthz();
        }
    },
    then({ reader, other, digest }) {
        reader === "xx topic Notification (info)";
        other === "Spec topic Notification (info)";
        digest.includes("Spec note") && digest.includes("xx topic") && !digest.includes("Spec topic");
    }
});
