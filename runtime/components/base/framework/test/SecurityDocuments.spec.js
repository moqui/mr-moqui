// The security inventories of docs/security against the code they describe, so that a key, a secret or an encrypted field
// added in the code fails here until its document names it: the key policy's keyring purposes with their lifetimes and
// every secret of the conf schema (Key-Policy.md, ASVS 11.1.1 and 11.1.2), and the encrypted fields of the framework's
// entities (Attack-Surface-Data.md), the fields named for a secret (Data-Classes.md), and each default a document states of a setting (Key-Policy.md, Logs.md for ASVS 16.1.1,
// External-Systems.md for 13.1.2 and 13.1.3). They are read from the checkout: a runtime with no docs directory skips.
// Does not prove: that what a document says of a key is right, but for a signing key's lifetime.
// Run: ./moq test framework --spec SecurityDocuments
const KEYS = "org.moqui.admin.OperationServices.get#Keys"

// The text of a file of docs/security of the checkout this runtime, or the one its scratch runtime was made from, is in
function document(name) {
    const checkout = String(ec.factory.getRuntimePath()).replace(/\/runtime(\/.*)?$/, "")
    const file = ec.resource.getLocationReference(checkout + "/docs/security/" + name)
    if (!file?.getExists()) skip("no docs/security/" + name + " beside this runtime")
    return file.getText()
}

// A setting's selector with no keys: datasource[transactional]@password is datasource@password
const plain = text => text.replace(/\[[^\]]*\]/g, "")
// A lifetime as the policy's table writes it
const LIFETIMES = {1: /\| 1 day \|/, 7: /\| 7 days \|/, 30: /\| 30 days \|/, 365: /\| 365 days \|/}

feature("the key policy names every purpose of the keyring, with its lifetime, and every secret of the conf schema", {
    given() {
        // ADMIN_OPERATION_VIEW, by ADMIN
        login("john.doe")
    },
    when() {
        const policy = plain(document("Key-Policy.md"))
        const out = ec.service.sync().name(KEYS).call()
        const rows = policy.split("\n")
        const purposes = Array.from(out.purposeList)
        const secrets = [...Array.from(out.generatedList), ...Array.from(out.externalList)].map(String)
        return {
            purposes: purposes.length,
            secrets: secrets.length,
            unnamed: purposes.filter(({purpose}) => !rows.some(row => row.startsWith("| `" + purpose + "` |"))).map(({purpose}) => purpose),
            otherLifetime: purposes
                .filter(({purpose, kind, lifetimeDays}) => {
                    const row = rows.find(line => line.startsWith("| `" + purpose + "` |")) || ""
                    if (kind === "encryption") return !row.includes("| encryption")
                    // Git LFS tokens live hours, which the service rounds up to a day
                    return !row.includes("| signing |") || !(purpose === "lfs-token" ? /\| 2 hours \|/ : LIFETIMES[Number(lifetimeDays)] || /$^/).test(row)
                })
                .map(({purpose}) => purpose),
            // `element@one`, `@two` names both attributes of the element
            unnamedSecrets: secrets.filter(secret => {
                const [element, attribute] = secret.split("@")
                return !rows.some(row => row.includes("`" + secret + "`") || (row.includes("`" + element + "@") && row.includes("`@" + attribute + "`")))
            })
        }
    },
    then({purposes, secrets, unnamed, otherLifetime, unnamedSecrets}) {
        // the control: the service answered both lists
        purposes >= 12
        secrets >= 35
        unnamed == []
        otherLifetime == []
        unnamedSecrets == []
    },
    cleanup() {
        logout()
    }
})

feature("the list of encrypted fields is the entity files' own", {
    when() {
        const text = document("Attack-Surface-Data.md")
        const start = text.indexOf("### Encrypted fields")
        const section = text.slice(start, text.indexOf("of them also have `enable-audit-log`", start))
        const listed = new Set()
        for (const line of section.split("\n").filter(line => line.trim().startsWith("- "))) {
            let entity = ""
            // a remark in brackets names no field, a file's name is no entity's
            for (const [, name] of line.replace(/\([^)]*\)/g, "").matchAll(/`([^`]+)`/g)) {
                if (name.endsWith(".xml")) continue
                if (!name.startsWith(".")) entity = name.split(".")[0]
                listed.add(entity + "." + name.split(".")[1])
            }
        }
        const inFiles = new Set()
        const read = directory => {
            for (const child of directory.getDirectoryEntries()) {
                if (child.isDirectory()) read(child)
                else if (child.getFileName().endsWith(".xml")) {
                    let entity = ""
                    for (const [tag, name] of child.getText().replace(/<!--[\s\S]*?-->/g, "").matchAll(/<(?:extend-)?entity\s[^>]*?entity-name="([^"]+)"|<field\s[^>]*>/g)) {
                        if (name) entity = name.split(".").pop()
                        else if (tag.includes('encrypt="true"')) inFiles.add(entity + "." + tag.match(/\sname="([^"]+)"/)[1])
                    }
                }
            }
        }
        const absent = []
        for (const component of ["framework", "mr-mantle", "dev-aide"]) {
            const directory = ec.resource.getLocationReference("component://" + component + "/entity")
            if (directory?.getExists()) read(directory)
            else absent.push(component)
        }
        return {
            absent,
            count: inFiles.size,
            unlisted: [...inFiles].filter(name => !listed.has(name)),
            gone: absent.length ? [] : [...listed].filter(name => !inFiles.has(name))
        }
    },
    then({count, unlisted, gone}) {
        count > 40
        unlisted == []
        gone == []
    }
})

// ASVS 14.2.4, the class Secret of Data-Classes.md at rest. It goes by names: a secret in a field whose name says nothing is
// not seen, nor what a service writes into a field the list calls a hash.
feature("a field named for a secret is encrypted, a hash, or on the list of what is neither", {
    when() {
        const text = document("Data-Classes.md")
        const start = text.indexOf("### Fields named for a secret")
        const section = text.slice(start, text.indexOf("\n### ", start))
        const listed = [...section.matchAll(/`(\w+\.\w+)`/g)].map(([, name]) => name)
        const clear = []
        let encrypted = 0
        for (const child of ec.resource.getLocationReference("component://framework/entity").getDirectoryEntries()) {
            if (!child.getFileName().endsWith(".xml")) continue
            let entity = ""
            for (const [tag, name] of child.getText().replace(/<!--[\s\S]*?-->/g, "").matchAll(/<(?:extend-)?entity\s[^>]*?entity-name="([^"]+)"|<field\s[^>]*>/g)) {
                if (name) { entity = name.split(".").pop(); continue }
                const field = tag.match(/\sname="([^"]+)"/)[1]
                if (!/password|secret|token|credential|cookie|passphrase|privatekey|apikey|loginkey/i.test(field)) continue
                if (tag.includes('encrypt="true"')) encrypted++
                else if (/\stype="text-(?!indicator)/.test(tag) && !/(Hash|HashType|Salt|Wrap|Id)$/.test(field)) clear.push(entity + "." + field)
            }
        }
        return {encrypted, unlisted: clear.filter(name => !listed.includes(name)), gone: listed.filter(name => !clear.includes(name))}
    },
    then({encrypted, unlisted, gone}) {
        // the control: the entity files were read
        encrypted > 15
        unlisted == []
        gone == []
    }
})

// ASVS 14.2.4, the class Restricted. By names too: people's content in a field with another name is not seen.
feature("a field named for what a person wrote, said or was is encrypted, or in the list with the reason it is not", {
    when() {
        const text = document("Data-Classes.md")
        const start = text.indexOf("### Restricted fields")
        const listed = new Set(Array.from(text.slice(start, text.indexOf("\n## ", start)).matchAll(/`([A-Z]\w+\.\w+)`/g)).map(([, name]) => name))
        const NAMED = /^(body|bodyText|bodyHtml|bodyJson|contentJson|messageText|text|valueText|snippet|subject|headersString|latitude|longitude|summary|compactionSummary|resultSummary|argumentsJson|resultText|resultJson|parameters|results|noteText|answerText)$|ssn|taxId|birth|passport|idValue|medical|salary/i
        const fields = new Set()
        const clear = []
        for (const child of ec.resource.getLocationReference("component://framework/entity").getDirectoryEntries()) {
            if (!child.getFileName().endsWith(".xml")) continue
            let entity = ""
            for (const [tag, name] of child.getText().replace(/<!--[\s\S]*?-->/g, "").matchAll(/<(?:extend-)?entity\s[^>]*?entity-name="([^"]+)"|<field\s[^>]*>/g)) {
                if (name) { entity = name.split(".").pop(); continue }
                const field = tag.match(/\sname="([^"]+)"/)[1]
                fields.add(entity + "." + field)
                if (NAMED.test(field) && !/addressName/i.test(field) && !tag.includes('encrypt="true"')) clear.push(entity + "." + field)
            }
        }
        return {clear: clear.length, unlisted: clear.filter(name => !listed.has(name)), gone: [...listed].filter(name => !fields.has(name))}
    },
    then({clear, unlisted, gone}) {
        // the control: the entity files were read
        clear > 30
        unlisted == []
        gone == []
    }
})

feature("each default the documents state of a setting is the default conf's", {
    when() {
        const conf = ec.resource.getLocationReference("component://framework/conf/MoquiDefaultConf.xml").getText().replace(/<!--[\s\S]*?-->/g, "")
        const stated = []
        const wrong = []
        for (const name of ["Key-Policy.md", "Logs.md", "External-Systems.md", "Third-Party-Components.md", "Data-Classes.md"]) {
            // `element@attribute` (default), the element with its parents or without; a remark in brackets has a space
            for (const [, element, attribute, text] of document(name).matchAll(/`([\w\/-]+)@([\w-]+)` \(`?([^)`\s]+)`?\)/g)) {
                const own = element.split("/").pop()
                const found = conf.match(new RegExp("<" + own + "\\b[^>]*?\\s" + attribute + '="([^"]*)"'))
                stated.push(attribute)
                if (!found || found[1] !== text) wrong.push(name + ": " + element + "@" + attribute + " is " + (found ? found[1] : "not in the conf") + ", not " + text)
            }
        }
        return {stated: stated.length, wrong}
    },
    then({stated, wrong}) {
        stated > 30
        wrong == []
    }
})

feature("the certifier's guide says what to set for each requirement that a setting decides, and for no other", {
    when() {
        const chapters = Array.from(document("proofs/README.md").matchAll(/\]\((V\d+-[\w-]+\.md)\)/g)).map(([, name]) => name)
        const decided = new Set()
        for (const name of chapters)
            for (const [, id] of document("proofs/" + name).matchAll(/^\| v5\.0\.0-([\d.]+) \| \d \| [^|]* \| Configuration \|/gm)) decided.add(id)
        const guide = document("proofs/Certifier-Guide.md")
        const named = new Set()
        for (const [, cell] of guide.slice(guide.indexOf("## The settings")).matchAll(/^\| (\d[\d., to]*) \|/gm))
            for (const part of cell.split(",")) {
                const [first, last] = part.trim().split(" to ")
                const [chapter, section, number] = first.split(".")
                for (let at = Number(number); at <= Number((last || first).split(".")[2]); at++) named.add([chapter, section, at].join("."))
            }
        return {count: decided.size, missing: Array.from(decided).filter(id => !named.has(id)), other: Array.from(named).filter(id => !decided.has(id))}
    },
    then({count, missing, other}) {
        count > 30
        missing == []
        other == []
    }
})
