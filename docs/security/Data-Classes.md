# Data classes

The framework's data by how much protection it needs, and what each class gets. An application puts its own fields in
these classes in its own document. A class is a description, not a setting: nothing in the code reads it, and what
protects a value is what the table says.

| Class | What is in it |
| --- | --- |
| **Secret** | Keys, passwords and tokens: [the secret inventory](Attack-Surface-Data.md#secret-inventory), [the encrypted fields](Attack-Surface-Data.md#encrypted-fields) but for `PartyIdentification.idValue`, password hashes, vault items |
| **Restricted** | Data that does harm to a person when it is read: government and tax identification numbers, the content of mail, chat, calls, recordings and voicemail, live locations, and a conversation with an agent that its user made [private](../ai/Assist.md#private-conversations) |
| **Confidential** | Data of people and of the business: accounts with their names and addresses, visits, files in drives, the other conversations with agents, the findings and reports of a [self audit](../ai/Self-Audit.md) (its report of security problems among them), logs and audit rows |
| **Internal** | How the system is set up: authorization rows, jobs, screens' settings, conf values that are not secrets |
| **Public** | What a page or a file open to anyone shows |

| Protection | Secret | Restricted | Confidential | Internal | Public |
| --- | --- | --- | --- | --- | --- |
| At rest | Encrypted by the server ([Key policy](Key-Policy.md)); a password and a login key only as a hash | Encrypted only where the field says `encrypt="true"`; a chat room can be end to end encrypted. The rest is as safe as the disk | The disk's encryption, which is the host's | The same | - |
| On the network | TLS; plain HTTP, and phones without TLS, are off until turned on | The same | The same | The same | The same |
| Read by | The server's code. A stored secret is not shown again; the generic tools refuse these entities or mask the field | The people it belongs to or is shared with, by the service that owns it | Artifact authorization, entity filters and the services' own checks | Administrators | Anyone |
| In logs | Masked by the name of the parameter or setting; each read of an encrypted field is a row of `SecretAccessLog` | No rule by class: a line is masked by a parameter's name only | The same; user ids and addresses are written | Written | Written |
| Kept | Until it is replaced or removed | A chat room's by the room's own retention; conversations with an agent, recordings and captions as [Logs](Logs.md#tables-of-events) says; mail and the rest until someone deletes it | Logs, conversations and self audits as [Logs](Logs.md) says; the rest until someone deletes it | Until changed | Until changed |
| In a backup | Yes, still encrypted; the key is in the recovery bundle, not in the backup | Yes | Yes | Yes | Yes |

A value that is only encoded (Base64 in a header, a signed cookie's text) is in the class of what it holds: encoding
and signing hide nothing.

## What the deployer decides

Whether the disk and the database's volume are encrypted; how long personal data is kept where the table says "until
someone deletes it"; and whether a law puts one of these fields in a stricter class.
