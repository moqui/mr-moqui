// The rows of the Mesh browser walk in the acceptance suite (test/acceptance/client/MeshWalk; plans/archive/Chat-Mesh.md §5): a
// mesh radio on a bridge left disabled, so nothing opens it (a test send finds it not connected), with what it heard (a
// repeater and a message) on its row; john.doe's own radio linked to his account through it, as the adapter links a code
// sent from the radio; a room of his, which that radio follows with tag 1. ./moq accept basic-comms runs this spec on its
// server's scratch database (the suite's server specs); for another server:
//     moqui test basic-comms --acceptance --spec MeshWalkFixtures --db existing
// Each row is made only when it is missing. Not demo data, so no production load reaches it.
const MESH = "org.moqui.chat.MeshServices"
const BRIDGE = "MESH_WALK"
const RADIO = "MESH_WALK_RADIO"
// a radio's public key, hex: made for the walk, never a real radio's
const KEY = "d1e2f3a4b5c6" + "0".repeat(52)
const ROOM_NAME = "Mesh walk room"

function sys(run) {
    const wasDisabled = ec.artifactExecution.disableAuthz()
    try {
        return run()
    } finally {
        if (!wasDisabled) ec.artifactExecution.enableAuthz()
    }
}

function call(name, parameters) {
    const out = sys(() => ec.service.sync().name(name).parameters(parameters || {}).call()) || {}
    const errors = ec.message.getErrorsString()
    ec.message.clearErrors()
    return Object.assign({errors}, out)
}

spec({stepwise: true})

feature("the walk's radio is on a disabled bridge, with what it heard", {
    when() {
        sys(() => {
            if (!ec.entity.find("moqui.chat.ChatBridge").condition("chatBridgeId", BRIDGE).count()) {
                ec.entity.makeValue("moqui.chat.ChatBridge").setAll({chatBridgeId: BRIDGE, name: "Walk radio",
                    typeEnumId: "CbtMeshCore", adapterName: "meshcore", statusId: "CbsDisabled"}).create()
            }
            const now = Date.now()
            const heard = {
                contacts: [{name: "Ridge", key: "07".repeat(32), fingerprint: "0707 0707 0707 0707", kind: "repeater", hops: 1,
                    lastHeard: now - 60000, lat: null, lon: null}],
                messages: [{at: now - 120000, kind: "channel", from: "Ann", text: "Walk check on the public channel"}]
            }
            const radio = ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", RADIO).one()
            if (radio == null) {
                ec.entity.makeValue("moqui.chat.MeshRadio").setAll({meshRadioId: RADIO, chatBridgeId: BRIDGE,
                    radioName: "Walk radio",
                    networkEnumId: "MnMeshCore", connectionKind: "serial", serialPath: "/dev/mesh-walk-none"}).create()
                // what its node last read of it: its running state
                ec.entity.makeValue("moqui.chat.MeshRadioState").setAll({meshRadioId: RADIO, statusId: "MrsNotConnected",
                    heardJson: JSON.stringify(heard), heardDate: ec.user.nowTimestamp}).createOrUpdate()
            }
        })
        return sys(() => ec.entity.find("moqui.chat.MeshRadio").condition("meshRadioId", RADIO).one())
    },
    then(radio) {
        radio != null
        radio.chatBridgeId == BRIDGE
    }
})

feature("john.doe's radio is linked through it and follows his room", {
    when() {
        ec.user.internalLoginUser("john.doe")
        const linked = sys(() =>
            ec.entity.find("moqui.chat.ChatAddress").condition("externalKey", KEY).condition("thruDate", null).one()
        )
        if (linked == null) {
            // a code is made after the user confirmed who they are
            call("org.moqui.sso.RecentAuthServices.reauthenticate#User", {password: "moqui"})
            const code = call(MESH + ".create#LinkCode", {})
            call(MESH + ".link#Address", {
                chatBridgeId: BRIDGE,
                externalKey: KEY,
                addressName: "Walk handheld",
                linkCode: code.linkCode
            })
        }
        const room = sys(() =>
            ec.entity
                .find("moqui.chat.ChatRoom")
                .condition("roomName", ROOM_NAME)
                .condition("createdByUserId", ec.user.userId)
                .list()
        )[0]
        const chatRoomId = room
            ? room.chatRoomId
            : call("org.moqui.chat.ChatServices.create#Room", {roomTypeEnumId: "private", roomName: ROOM_NAME}).chatRoomId
        const followed = call(MESH + ".store#Follow", {chatBridgeId: BRIDGE, externalKey: KEY, chatRoomId, tagNum: 1})
        return {chatRoomId, followed, mine: call(MESH + ".get#MyMesh", {})}
    },
    then({chatRoomId, followed, mine}) {
        chatRoomId != null
        followed.errors == "" && followed.reasonCode == null && followed.tagNum == 1
        mine.addressList.some(address => address.externalKey == KEY || address.addressName == "Walk handheld")
    }
})
