// The process stories of the loaded components for an application, org.moqui.hemp.StoryServices (docs/tools/Dev-AIDE.md, The sets
// on a server): find#Stories lists them with their counts, get#Story reads one by its component's name and its own, and both
// are for those who hold HEMP_STORY_VIEW alone. The framework's own stories are read here: what is checked is how the services
// answer, not what a story says.
// Run: ./moq test framework --spec HempStories
const H = "org.moqui.hemp.StoryServices."
const readerId = "SPEC_HEMP_READER"
const otherId = "SPEC_HEMP_OTHER"

const make = (entityName, fields) => ec.entity.makeValue(entityName).setFields(fields, true, null, null).create()
function as(username, action) {
    ec.user.internalLoginUser(username)
    try {
        return action()
    } finally {
        ec.message.clearErrors()
        ec.user.internalLoginUser("john.doe")
    }
}
// What a service answers, with the message it refuses with, if it does.
function invoke(name, parameters = {}) {
    let out = {}
    let thrown = ""
    try {
        out = ec.service.sync().name(H + name).parameters(parameters).call() || {}
    } catch (e) {
        thrown = String(e.message || e)
    }
    const error = thrown + (ec.message.hasError() ? ec.message.getErrorsString() : "")
    ec.message.clearErrors()
    return Object.assign({}, out, {error})
}

spec({
    setupSpec() {
        ec.user.internalLoginUser("john.doe")
        ec.artifactExecution.disableAuthz()
        make("moqui.security.UserAccount", {userId: readerId, username: "spec.hemp.reader", userFullName: "Spec story reader"})
        make("moqui.security.UserAccount", {userId: otherId, username: "spec.hemp.other", userFullName: "Spec other user"})
        make("moqui.security.UserGroup", {userGroupId: "SPEC_HEMP_READERS", description: "Spec story readers"})
        make("moqui.security.UserGroupPermission", {userGroupId: "SPEC_HEMP_READERS", userPermissionId: "HEMP_STORY_VIEW", fromDate: 0})
        make("moqui.security.UserGroupMember", {userGroupId: "SPEC_HEMP_READERS", userId: readerId, fromDate: 0})
    },
    cleanupSpec() {
        ec.artifactExecution.enableAuthz()
        ec.user.logoutUser()
    }
})

feature("a holder of the permission lists the stories of the loaded components, and reads one as its lanes and steps in order", {
    when() {
        return as("spec.hemp.reader", () => {
            const all = invoke("find#Stories")
            const own = invoke("find#Stories", {component: "framework"})
            return {
                all,
                own,
                listed: Array.from(own.stories || []).find(row => row.story === "EntitySync") || {},
                read: invoke("get#Story", {component: "framework", story: "EntitySync"}),
                highLevel: invoke("get#Story", {component: "framework", story: "RunApplications"}),
                timeFlow: invoke("get#Story", {component: "framework", story: "WorkByTheClock"})
            }
        })
    },
    then({all, own, listed, read, highLevel, timeFlow}) {
        all.error == ""
        all.setCount > 0
        own.stories.length > 0
        own.stories.every(row => row.component === "framework" && !row.problem)
        all.stories.length >= own.stories.length
        listed.title == read.title
        listed.stepCount == read.steps.length
        listed.laneCount == read.lanes.length
        read.error == ""
        read.hash.length == 64
        read.steps.every(step => read.lanes.some(lane => lane.laneId === step.laneId))
        // each step leads to the one after it, the last to none
        read.steps.map(step => step.leadsTo.map(lead => lead.key).join()).join("|") ==
            read.steps.slice(1).map(step => step.stepId).concat("").join("|")
        read.steps[0].sentence.includes(read.steps[0].action)
        highLevel.steps[0].detail.story == "SignIn"
        highLevel.steps[0].detail.loaded == true
        timeFlow.kind == "time-flow"
        timeFlow.steps.every(step => step.period)
    }
})

feature("a story is read by its name: another name, or a path, is no story of a loaded component", {
    when() {
        const read = (component, story) => as("spec.hemp.reader", () => invoke("get#Story", {component, story}))
        return {
            unknown: read("framework", "NoSuchStory"),
            path: read("framework", "story/EntitySync"),
            component: read("no-such-component", "EntitySync"),
            none: as("spec.hemp.reader", () => invoke("find#Stories", {component: "no-such-component"}))
        }
    },
    then({unknown, path, component, none}) {
        unknown.error.includes("STORY_UNAVAILABLE")
        path.error.includes("STORY_UNAVAILABLE")
        path.steps == null
        component.error.includes("STORY_UNAVAILABLE")
        none.error == ""
        none.stories.length == 0
    }
})

feature("a user without the permission is refused both, with the reason", {
    when() {
        return as("spec.hemp.other", () => ({
            list: invoke("find#Stories"),
            read: invoke("get#Story", {component: "framework", story: "EntitySync"})
        }))
    },
    then({list, read}) {
        list.error.includes("STORY_VIEW_REQUIRED")
        list.error.includes("HEMP_STORY_VIEW")
        list.stories == null
        read.error.includes("STORY_VIEW_REQUIRED")
        read.steps == null
    }
})
