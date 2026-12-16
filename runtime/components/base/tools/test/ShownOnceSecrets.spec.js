// A secret that a screen shows as text (a key, a token, a password or codes made just now, shown once; the key of an
// authenticator) is in an ai-opt-out section, so neither the page that Assist reads in the browser nor the terminal render of its
// screen tool has it (docs/ai/Assist.md "AI opt-out"; docs/dev/Practices-App-Dev.md). What an agent's render writes in place
// of such a section is AiOptOut's and LlmGatewayKey's; here each of the framework's screens is checked to have the mark.
// Run: ./moq test tools --spec ShownOnceSecrets
const SYSTEM = "component://tools/screen/System/", SETTINGS = "component://basic-comms/screen/BasicComms/Settings/"
const SHOWN = [
    [SYSTEM + "Security/UserAccount/UserAccountDetail.xml", ["${code1}", "${code2}", "${code3}"]],
    [SYSTEM + "Security/UserAccount/UserAccountDetail/VerifyTotp.xml", ["${qrSecret}", "${dataUri}"]],
    [SYSTEM + "Llm/Gateway/ClientDetail.xml", ["${madeKey}"]],
    [SYSTEM + "EdgeClients/Clients.xml", ["${newCode}"]],
    [SYSTEM + "Instances/InstanceDetail.xml", ["${newPairing.code}"]],
    [SETTINGS + "ChatApps.xml", ["${newXmppPassword}"]],
    [SETTINGS + "PhoneDevicesTui.xml", ["${newCredentials}"]],
    [SETTINGS + "Chat.xml", ["${meshNewCodeText}"]],
    [SETTINGS + "Devices.qvue", ["{{recoveryKey}}"]],
    [SETTINGS + "PhoneDevices.qvue", ["{{f.value}}"]],
]

// the places of words in a screen that are in no element marked ai-opt-out (or data-ai-opt-out, in a .qvue)
function unmarked(location, words) {
    const text = ec.resource.getLocationText(location, false).replace(/<!--[\s\S]*?-->|<actions>[\s\S]*?<\/actions>|<script>[\s\S]*?<\/script>/g, "")
    const open = []
    let found = 0
    const bare = []
    // a tag with its quoted attributes, or the words
    const token = /<(\/?)([A-Za-z][\w:-]*)((?:"[^"]*"|[^">])*?)(\/?)>|[^<]+/g
    for (let match = token.exec(text); match; match = token.exec(text)) {
        if (match[0].includes(words)) {
            found++
            if (!open.some((one) => one.marked) && !/ai-opt-out="(true|section|field)"/.test(match[0])) bare.push(match[0].trim().slice(0, 80))
        }
        if (!match[2]) continue
        if (match[1]) { const at = open.map((one) => one.name).lastIndexOf(match[2]); if (at >= 0) open.splice(at) }
        else if (!match[4]) open.push({name: match[2], marked: /ai-opt-out="(true|section|field)"/.test(match[3])})
    }
    return found ? bare : [words + " is not in " + location]
}

feature("each secret that a framework screen shows as text is kept from AI", {
    expect() {
        SHOWN.flatMap(([location, list]) => list.flatMap((words) => unmarked(location, words))) == []
        // the check sees one that is not
        unmarked(SYSTEM + "EdgeClients/Clients.xml", "${newCodeExpire}").length == 1
    },
})
