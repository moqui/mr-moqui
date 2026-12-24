// Mesh (plans/archive/Chat-Mesh.md §4.2, §4.3, CM3; docs/interfaces/Chat-Mesh.md): a person's radio is linked to their
// account with a one-time code and unlinked at once, through org.moqui.chat.MeshServices as the screens and the adapter
// call them; another user cannot unlink it; a radio's TCP host is a local address; admin commands over the mesh are
// turned on only with a strong sign-in, and the trusted mark only by another holder of MESH_ADMIN_TRUST (CM6); a radio
// running Meshtastic is saved with its network and says it needs moqui-gpl-helper (CM11b). The radio itself (the line
// grammar, what goes out, delivery) is crates/moqui-channels/src/mesh/tests.rs against fake radios, and
// tests/meshtastic.rs against a fake helper. Settings, Chat is rendered once,
// in BasicComms.spec.js (its Mesh section with it), and System, Chat Bridges in BasicCommsBridges.spec.js.
// Run: ./moq test basic-comms --spec BasicCommsMesh
const MESH = "org.moqui.chat.MeshServices"
const OTHER = "BASIC_COMMS_MESH"
// radios' public keys, hex: made for the spec, never a real radio's
const KEY = "a1b2c3d4e5f6" + "0".repeat(52)
const OTHER_KEY = "c1d2e3f4a5b6" + "0".repeat(52)
const BRIDGE = "SPEC_MESH_FOLLOW"
const OTHER_PASSWORD = "Spec-Mesh-Neighbor-1"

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
// a new code to link a radio, for the signed-in user, who has confirmed who they are as Settings, Chat, Mesh asks
function linkCode(password = "moqui") {
    call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {password})
    return call(MESH + ".create#LinkCode", {})
}

spec({
    setupSpec() {
        sys(() => {
            ec.entity.makeValue("moqui.security.UserAccount").setAll({userId: OTHER, username: "basic.comms.mesh",
                userFullName: "Mesh Neighbor", currentPassword: ec.user.hashPassword(OTHER_PASSWORD), passwordHashType: "argon2",
                passwordSalt: "", passwordBase64: "N"}).createOrUpdate()
            // a key left by an earlier run is unlinked
            ec.entity
                .find("moqui.chat.ChatAddress")
                .condition("externalKey", "in", [KEY, OTHER_KEY])
                .condition("thruDate", null)
                .updateAll({thruDate: ec.user.nowTimestamp})
        })
    }
})

feature("a radio is linked with a one-time code made after a recent sign-in, good once, and unlinked at once by its user only", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const code = linkCode()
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

// ASVS 15.4.2: the code is read under its row's lock, so the second of two radios waits for the first and finds it used
feature("one code links one radio, also when two send it at once", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const code = linkCode()
        const said = parallel(2, (n, args) => {
            ec.artifactExecution.disableAuthz()
            sleep(n * 100)
            const out = ec.service.sync().name(args.service).parameters({externalKey: args.keys[n], linkCode: args.linkCode}).call()
            // the first holds its transaction open while the second comes
            if (n === 0) sleep(300)
            return {reasonCode: out.reasonCode ?? null, chatAddressId: out.chatAddressId ?? null}
        }, {service: MESH + ".link#Address", keys: [KEY, OTHER_KEY], linkCode: code.linkCode})
        for (const {chatAddressId} of said) if (chatAddressId) call(MESH + ".unlink#Address", {chatAddressId})
        return {said}
    },
    then({said}) {
        said[0].reasonCode == null && said[0].chatAddressId != null
        said[1].reasonCode == "badCode" && said[1].chatAddressId == null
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

feature("a radio on the network is saved with that network not trusted, and an administrator may always turn trust off", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const saved = call(MESH + ".store#Radio", {name: "Spec radio on the network", connectionKind: "tcp", tcpHost: "192.168.1.50"})
        const off = call(MESH + ".store#Radio", {meshRadioId: saved.meshRadioId, trustNetwork: "N"})
        const radio = Array.from(call(MESH + ".find#Radios", {}).radioList || []).find(row => row.meshRadioId == saved.meshRadioId) || {}
        ec.message.clearAll()
        sys(() => {
            ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", saved.meshRadioId).deleteAll()
            ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", saved.meshRadioId).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", saved.chatBridgeId).deleteAll()
        })
        return {saved, off, radio}
    },
    then({saved, off, radio}) {
        saved.errors == "" && off.errors == ""
        radio.trustNetwork === false && radio.linkTrusted === false
    }
})

feature("a radio running Meshtastic is saved with its network's bridge and port, and says it needs moqui-gpl-helper", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const unknown = call(MESH + ".store#Radio", {
            name: "Spec radio of no network",
            networkEnumId: "MnNoSuchMesh",
            connectionKind: "serial",
            serialPath: "/dev/ttyACM9"
        })
        const saved = call(MESH + ".store#Radio", {
            name: "Spec Meshtastic radio",
            networkEnumId: "MnMeshtastic",
            connectionKind: "tcp",
            tcpHost: "127.0.0.1"
        })
        const warning = ec.message.messages.join(" | ")
        ec.message.clearAll()
        const listed = call(MESH + ".find#Radios", {})
        const radio = Array.from(listed.radioList || []).find(row => row.meshRadioId == saved.meshRadioId) || {}
        const bridge = sys(() => ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", saved.chatBridgeId).one())
        const kinds = {typeEnumId: bridge?.typeEnumId, adapterName: bridge?.adapterName}
        // its key stays in the radio: custody is refused, not asked of it
        const care = call("org.moqui.chat.MeshRadioServices.find#RadioCare", {})
        const careOf = Array.from(care.radioList || []).find(row => row.meshRadioId == saved.meshRadioId) || {}
        sys(() => {
            ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", saved.meshRadioId).deleteAll()
            ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", saved.meshRadioId).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", saved.chatBridgeId).deleteAll()
        })
        return {unknown, saved, warning, listed, radio, kinds, careOf}
    },
    then({unknown, saved, warning, listed, radio, kinds, careOf}) {
        unknown.reasonCode == "badNetwork"
        saved.errors == "" && saved.meshRadioId != null
        kinds.typeEnumId == "CbtMeshtastic" && kinds.adapterName == "meshtastic"
        // the helper comes beside moqui in the packages, or the operator installs it: said when the radio is added and on
        // the radio until it is found
        warning.includes("needs moqui-gpl-helper on the server")
        radio.networkEnumId == "MnMeshtastic" && radio.connectionText == "TCP 127.0.0.1:4403"
        radio.helperName == "moqui-gpl-helper" && radio.helperFound == null && radio.directTextMax == 200
        listed.networkList.some(network => network.networkEnumId == "MnMeshtastic" && network.port == 4403)
        careOf.keyOffered === false
    }
})

// D4 (plans/archive/Data-Model-Review.md): what the node holding a radio reads of it, and a test send asked of it, are its
// MeshRadioState; the radio's own row (its settings and key) is not written by them
feature("a radio's running state is written to its state row, never to the radio's own row", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const saved = call(MESH + ".store#Radio", {name: "Spec state radio", connectionKind: "serial", serialPath: "/dev/ttyACM8"})
        const radioRow = () => sys(() => ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", saved.meshRadioId).one())
        const stateRow = () => sys(() => ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", saved.meshRadioId).one())
        const made = stateRow()
        const stampBefore = Number(radioRow().lastUpdatedStamp)
        const test = call(MESH + ".send#RadioTest", {meshRadioId: saved.meshRadioId, text: "Spec state test"})
        // as the adapter writes a frame: the state only
        sys(() => ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", saved.meshRadioId)
            .updateAll({statusId: "MrsConnected", lastError: "spec frame", batteryMv: 4100}))
        const stampAfter = Number(radioRow().lastUpdatedStamp)
        const state = stateRow()
        const listed = Array.from(call(MESH + ".find#Radios", {}).radioList || []).find(row => row.meshRadioId == saved.meshRadioId) || {}
        sys(() => {
            ec.entity.find("moqui.chat.MeshRadioState").condition("meshRadioId", saved.meshRadioId).deleteAll()
            ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", saved.meshRadioId).deleteAll()
            ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", saved.chatBridgeId).deleteAll()
        })
        return {saved, made, test, stampBefore, stampAfter, state, listed}
    },
    then({saved, made, test, stampBefore, stampAfter, state, listed}) {
        saved.errors == "" && made.statusId == "MrsNotConnected"
        test.errors == "" && JSON.parse(state.testRequestJson).text == "Spec state test"
        stampAfter == stampBefore
        listed.statusId == "MrsConnected" && listed.lastError == "spec frame" && listed.batteryMv == 4100 && listed.testPending === true
    }
})

feature("an administrator unlinks another user's radio; only a follow's own user stops it", {
    when() {
        // the neighbor's radio, linked as the adapter links one
        ec.user.internalLoginUser("basic.comms.mesh")
        const theirCode = linkCode(OTHER_PASSWORD).linkCode
        const theirs = call(MESH + ".link#Address", {externalKey: OTHER_KEY, addressName: "Neighbor radio", linkCode: theirCode})
        // an administrator (john.doe holds ChatBridgeAdmin) may unlink it
        ec.user.internalLoginUser("john.doe")
        const adminUnlink = call(MESH + ".unlink#Address", {chatAddressId: theirs.chatAddressId})
        // john.doe's radio follows a room of his on a mesh bridge (disabled, so nothing opens it)
        const code = linkCode().linkCode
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

// Admin commands over a mesh (plans/archive/Chat-Mesh.md §4.6, CM6; org.moqui.chat.MeshAdminServices). The radio's side
// (the unlock, the confirmations, the replay checks, lock all) is crates/moqui-channels/src/mesh/admin_tests.rs.
const ADMIN = "org.moqui.chat.MeshAdminServices"

feature("turning admin commands on for a radio needs its own user's strong sign-in in the last hour", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const code = linkCode().linkCode
        const linked = call(MESH + ".link#Address", {externalKey: KEY, addressName: "Spec radio", linkCode: code})
        // an internal login is no sign-in at all, let alone one with a second factor
        const enabled = call(ADMIN + ".enable#AddressAdmin", {chatAddressId: linked.chatAddressId})
        const mine = call(ADMIN + ".get#MyMeshAdmin", {})
        ec.user.internalLoginUser("basic.comms.mesh")
        const other = call(ADMIN + ".enable#AddressAdmin", {chatAddressId: linked.chatAddressId})
        ec.user.internalLoginUser("john.doe")
        call(MESH + ".unlink#Address", {chatAddressId: linked.chatAddressId})
        return {linked, enabled, mine, other}
    },
    then({linked, enabled, mine, other}) {
        enabled.reasonCode == "reauthRequired" && enabled.errors.includes("second factor")
        mine.mayAdmin === true
        mine.addressList.some(address => address.chatAddressId == linked.chatAddressId && address.adminOn === false)
        // another user's radio is not named
        other.reasonCode == "notFound"
    }
})

feature("the trusted mark is set by another holder of MESH_ADMIN_TRUST, never by oneself, only over IP", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const self = call(ADMIN + ".grant#AdminTrust", {userId: "EX_JOHN_DOE", reason: "spec"})
        ec.user.internalLoginUser("basic.comms.mesh")
        const noPermission = call(ADMIN + ".grant#AdminTrust", {userId: "EX_JOHN_DOE", reason: "spec"})
        // a call with no signed-in request (a job, a script, a command over a mesh) never sets or ends one
        ec.user.internalLoginUser("john.doe")
        const noRequest = call(ADMIN + ".grant#AdminTrust", {userId: OTHER, reason: "the site's only admin"})
        // a mark as System, Mesh Admin sets it
        sys(() =>
            ec.entity
                .makeValue("moqui.chat.MeshAdminTrust")
                .setAll({meshAdminTrustId: "SPEC_MESH_TRUST", userId: OTHER, grantedByUserId: "EX_JOHN_DOE",
                    reason: "the site's only admin", fromDate: ec.user.nowTimestamp})
                .create()
        )
        const listed = call(ADMIN + ".find#MeshAdmins", {})
        ec.user.internalLoginUser("basic.comms.mesh")
        const theirs = call(ADMIN + ".get#MyMeshAdmin", {})
        const notListed = call(ADMIN + ".find#MeshAdmins", {})
        ec.user.internalLoginUser("john.doe")
        const endNoRequest = call(ADMIN + ".end#AdminTrust", {userId: OTHER})
        sys(() => ec.entity.find("moqui.chat.MeshAdminTrust").condition("meshAdminTrustId", "SPEC_MESH_TRUST").deleteAll())
        return {self, noPermission, noRequest, listed, theirs, notListed, endNoRequest}
    },
    then({self, noPermission, noRequest, listed, theirs, notListed, endNoRequest}) {
        self.reasonCode == "selfGrant" && self.errors != ""
        noPermission.reasonCode == "notAllowed"
        noRequest.reasonCode == "notOverIp"
        listed.trustList.some(trust => trust.userId == OTHER && trust.grantedByName == "John Doe")
        // shown to its user, with who set it and why
        theirs.trust.grantedByName == "John Doe" && theirs.trust.reason == "the site's only admin"
        notListed.reasonCode == "notAllowed"
        endNoRequest.reasonCode == "notOverIp"
    }
})

// A service a row names runs only when it is one the server names: a member's agentRef must be a
// chat@agent-entry-services service, a conversation's *ServiceName an implementation of its operation. A row written
// another way (a script, a command over a mesh) never picks the service a message or an operation runs.
feature("a service a row names runs only when it is one the server lists for that use", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const delivered = call("org.moqui.chat.ChatServices.deliver#AgentMessage", {
            chatRoomId: "SPEC_NO_ROOM",
            eventSeq: 1,
            agentUserId: "SPEC_NO_AGENT",
            agentRef: "org.moqui.chat.MeshAdminServices.lock#AllAddresses"
        })
        sys(() =>
            ec.entity
                .makeValue("moqui.agent.AgentConversation")
                .setAll({conversationId: "SPEC_MESH_CONV", userId: "EX_JOHN_DOE",
                    cancelServiceName: "org.moqui.chat.MeshAdminServices.lock#AllAddresses"})
                .createOrUpdate()
        )
        let cancelled
        try {
            cancelled = call("org.moqui.agent.ConversationServices.cancel#Run", {conversationId: "SPEC_MESH_CONV"})
        } catch (err) {
            ec.message.clearErrors()
            cancelled = {errors: String(err && err.message ? err.message : err)}
        }
        sys(() => ec.entity.find("moqui.agent.AgentConversation").condition("conversationId", "SPEC_MESH_CONV").deleteAll())
        return {delivered, cancelled}
    },
    then({delivered, cancelled}) {
        delivered.reasonCode == "notEntryService"
        cancelled.errors.includes("does not implement")
    }
})
