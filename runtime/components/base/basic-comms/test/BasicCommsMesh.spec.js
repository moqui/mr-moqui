// Mesh (plans/Chat-Mesh.md §4.2, §4.3, CM3; docs/interfaces/Chat-Mesh.md): a person's radio is linked to their account
// with a one-time code and unlinked at once, through org.moqui.chat.MeshServices as the screens and the adapter call
// them; another user cannot unlink it; a radio's TCP host is a local address. The radio itself (the line grammar, what
// goes out, delivery) is crates/moqui-channels/src/mesh/tests.rs against fake radios. Settings, Chat is rendered once,
// in BasicComms.spec.js (its Mesh section with it), and System, Chat Bridges in BasicCommsBridges.spec.js.
// Run: ./moq test basic-comms --spec BasicCommsMesh
const MESH = "org.moqui.chat.MeshServices"
const OTHER = "BASIC_COMMS_MESH"
// radios' public keys, hex: made for the spec, never a real radio's
const KEY = "a1b2c3d4e5f6" + "0".repeat(52)
const OTHER_KEY = "c1d2e3f4a5b6" + "0".repeat(52)
const BRIDGE = "SPEC_MESH_FOLLOW"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}
// a service as a screen calls it (the screen's artifact authorization covers it): the service's own checks decide
function call(name, parameters) {
    const out =
        sys(() =>
            ec.service
                .sync()
                .name(name)
                .parameters(parameters || {})
                .call()
        ) || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}

spec({
    setupSpec() {
        sys(() => {
            if (!ec.entity.find("moqui.security.UserAccount").condition("userId", OTHER).count()) {
                const account = ec.entity.makeValue("moqui.security.UserAccount")
                account.setFields({userId: OTHER, username: "basic.comms.mesh", userFullName: "Mesh Neighbor"}, true, null, null)
                account.create()
            }
            // a key left by an earlier run is unlinked
            ec.entity
                .find("moqui.chat.ChatAddress")
                .condition("externalKey", "in", [KEY, OTHER_KEY])
                .condition("thruDate", null)
                .updateAll({thruDate: ec.user.nowTimestamp})
        })
    }
})

feature("a radio is linked with a one-time code, good once, and unlinked at once by its user only", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const code = call(MESH + ".create#LinkCode", {})
        const shown = call(MESH + ".get#MyMesh", {})
        // the adapter, when the code comes from the radio of KEY
        const linked = call(MESH + ".link#Address", {
            chatBridgeId: null,
            externalKey: KEY,
            addressName: "Spec radio",
            linkCode: code.linkCode
        })
        const again = call(MESH + ".link#Address", {externalKey: KEY, linkCode: code.linkCode})
        const sender = call(MESH + ".find#Sender", {chatBridgeId: "NO_BRIDGE", externalKey: KEY})
        const mine = call(MESH + ".get#MyMesh", {})
        ec.user.internalLoginUser("basic.comms.mesh")
        const stranger = call(MESH + ".unlink#Address", {chatAddressId: linked.chatAddressId})
        ec.user.internalLoginUser("john.doe")
        const unlinked = call(MESH + ".unlink#Address", {chatAddressId: linked.chatAddressId})
        const after = call(MESH + ".find#Sender", {chatBridgeId: "NO_BRIDGE", externalKey: KEY})
        return {code, shown, linked, again, sender, mine, stranger, unlinked, after}
    },
    then({code, shown, linked, again, sender, mine, stranger, unlinked, after}) {
        code.errors == ""
        String(code.linkCode).match(/^[0-9]{8}$/) != null
        // shown once, when made: the server keeps only its hash
        shown.linkCode == null && shown.codeExpireDate > 0
        linked.reasonCode == null && linked.userName == "John Doe"
        linked.fingerprint == "a1b2 c3d4 e5f6 0000"
        // good once
        again.reasonCode == "badCode"
        sender.linked === true && sender.userId == "EX_JOHN_DOE"
        mine.codeExpireDate == null
        mine.addressList.some(address => address.chatAddressId == linked.chatAddressId && address.addressName == "Spec radio")
        // another user's unlink is refused, as for one that does not exist
        stranger.reasonCode == "notFound" && stranger.errors != ""
        unlinked.errors == ""
        after.linked === false
    }
})

feature("a radio's TCP host is a loopback or private address unless the conf allows any", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const publicHost = call(MESH + ".store#Radio", {
            name: "Spec radio far away",
            connectionKind: "tcp",
            tcpHost: "8.8.8.8",
            tcpPort: 5000
        })
        const noPath = call(MESH + ".store#Radio", {name: "Spec radio", connectionKind: "serial"})
        return {publicHost, noPath}
    },
    then({publicHost, noPath}) {
        publicHost.reasonCode == "publicHost" && publicHost.errors.includes("loopback or private")
        noPath.reasonCode == "badSerialPath"
    }
})

feature("an administrator unlinks another user's radio; only a follow's own user stops it", {
    when() {
        // the neighbor's radio, linked as the adapter links one
        ec.user.internalLoginUser("basic.comms.mesh")
        const theirCode = call(MESH + ".create#LinkCode", {}).linkCode
        const theirs = call(MESH + ".link#Address", {externalKey: OTHER_KEY, addressName: "Neighbor radio", linkCode: theirCode})
        // an administrator (john.doe holds ChatBridgeAdmin) may unlink it
        ec.user.internalLoginUser("john.doe")
        const adminUnlink = call(MESH + ".unlink#Address", {chatAddressId: theirs.chatAddressId})
        // john.doe's radio follows a room of his on a mesh bridge (disabled, so nothing opens it)
        const code = call(MESH + ".create#LinkCode", {}).linkCode
        const mine = call(MESH + ".link#Address", {externalKey: KEY, addressName: "Spec radio", linkCode: code})
        const room = call("org.moqui.chat.ChatServices.create#Room", {
            roomTypeEnumId: "private",
            roomName: "Spec mesh room"
        }).chatRoomId
        sys(() =>
            ec.entity
                .makeValue("moqui.chat.ChatBridge")
                .setAll({
                    chatBridgeId: BRIDGE,
                    name: "Spec mesh follow",
                    typeEnumId: "CbtMeshCore",
                    adapterName: "meshcore",
                    statusId: "CbsDisabled"
                })
                .create()
        )
        const follow = call(MESH + ".store#Follow", {chatBridgeId: BRIDGE, externalKey: KEY, chatRoomId: room})
        ec.user.internalLoginUser("basic.comms.mesh")
        const strangerEnd = call(MESH + ".end#MyFollow", {meshFollowId: follow.meshFollowId})
        ec.user.internalLoginUser("john.doe")
        const ownEnd = call(MESH + ".end#MyFollow", {meshFollowId: follow.meshFollowId})
        const ended = sys(() => ec.entity.find("moqui.chat.MeshFollow").condition("meshFollowId", follow.meshFollowId).one())
        call(MESH + ".unlink#Address", {chatAddressId: mine.chatAddressId})
        sys(() => {
            ec.entity.find("moqui.chat.MeshFollow").condition("chatBridgeId", BRIDGE).deleteAll()
            ec.entity.find("moqui.chat.ChatRoomBridge").condition("chatBridgeId", BRIDGE).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", BRIDGE).deleteAll()
        })
        return {theirs, adminUnlink, follow, strangerEnd, ownEnd, ended}
    },
    then({theirs, adminUnlink, follow, strangerEnd, ownEnd, ended}) {
        theirs.reasonCode == null && theirs.userName == "Mesh Neighbor"
        adminUnlink.errors == ""
        follow.reasonCode == null && follow.tagNum == 1 && follow.roomName == "Spec mesh room"
        strangerEnd.reasonCode == "notFound" && strangerEnd.errors != ""
        ownEnd.errors == ""
        ended.thruDate != null
    }
})
