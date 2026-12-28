// The acceptance walks of BasicComms (./moq accept basic-comms): fake-media calls and an encrypted room, run against
// basic-comms with its test conf (call media on a free loopback port) and the users and room of test/CallClientFixtures
// and test/CryptoClientFixtures; the phone's chat in the bundled shell (PhoneChat, and reactions, who reacted and Info by
// touch, PhoneReactions; the details tabs and a voice note at both widths, ChatDetails; the palette, Activity, Threads, the
// groups and the mail line, ChatDesktop; offline: server: false). ChatPalette is the palette's walk on the web. CallDirect
// is the direct path (peer to peer); CallNetwork, the calls on shaped networks, runs only under sudo
// scripts/call-network.sh and skips here, saying why. Chat's walks on the web with the users and number of
// test/acceptance/ChatWalkFixtures: Send later and Remind me (ChatSendLater), the invite links and the join page
// (ChatInvites), Add by phone number and a new chat with a number (ChatPhoneNumbers), Spam & blocked (ChatSpam), and the end of
// a long room kept in view (ChatKeepBottom); and a
// Compose draft left by browser Back to another document (ComposeBack), on chat.walk.a's mail account.
// A member who takes part in a call from a page of its own (CallOnOwnPage): to listen first, with what the page shows.
// One user in a call with two tabs, and another person (CallTabs).
// Mesh's settings and admin screens (MeshWalk) on the radio, address and follow of test/acceptance/MeshWalkFixtures.
// The Assist presenter in a call (PresenterFlow) on the presenter profile of test/acceptance/PresenterWalkFixtures: the
// server turns the presenter on, with a browser worker of its own as a child. A call recording exported as one video by
// the real media helper and played in Chromium (RecordingExportWalk) on the recording of
// test/acceptance/RecordingExportFixtures.
suite(["CallFlow", "CallOnOwnPage", "CallTabs", "CallGuestFlow", "MeetingBoards", "ChatLabels", "EncryptedCallFlow", "EncryptedChatFlow", "PhoneChat", "PhoneReactions", "ChatDetails", "ChatDesktop",
    "ChatPalette", "ChatSendLater", "ChatInvites", "ChatPhoneNumbers", "ChatSpam", "ChatKeepBottom", "ComposeBack", "PresenterFlow", "MeshWalk", "RecordingExportWalk", "CallDirect", "CallNetwork"], {
    server: { components: ["basic-comms"], specs: ["CallClientFixtures", "CryptoClientFixtures", "ChatWalkFixtures", "PresenterWalkFixtures", "MeshWalkFixtures",
        "RecordingExportFixtures"],
        properties: { moqui_conf__calls__presenter__enabled: "true" } },
})
