# Security proofs

The framework's standing against the OWASP Application Security Verification Standard (ASVS) 5.0.0, requirement by
requirement, and the proofs that show it. The plan is [Proofs-Initial](../../../plans/Proofs-Initial.md).

Status 2026-12-23: the set is being completed ([Proofs-Complete](../../../plans/Proofs-Complete.md)). The matrix now holds
level 3 too, from one reading of the code at mr-moqui `7b552bee5`; its rows, and the Gap rows of levels 1 and 2 that
later fixes closed, get their proofs batch by batch.

Status 2026-11-18: the responsibility matrix (phase P1) is written for levels 1 and 2, the harness that runs the
proofs (P2) is built, the framework's security client specs that prove a requirement are moved into proofs (P3), and
every level 1 row that can take a proof has one (P4), and so does every level 2 Framework and Configuration row (P5):
client features in a spec file per chapter, and in-process proofs (Rust tests and framework specs) where a client cannot
see the claim. The cross-references to five other standards and the certifier's guide are
written (P6); BOSS has its matrix and proofs (P7); and the desktop and mobile apps theirs against OWASP MASVS (P8).
A status is one reading of the code at mr-moqui `bf7034ec9`, mr-pass `d2dfa67` and mr-mantle `dff2c9fe`. A Framework
status is a claim until a proof shows it, and a Gap closes when its fix lands and a proof shows it.

To check a deployment, start with the [certifier's guide](Certifier-Guide.md). To find where mr-moqui stands from
another standard (the OWASP Top 10, the API and LLM Top 10s, NIST SP 800-63B, the CWE Top 25), see the
[cross-references](Cross-References.md).

## Who this is for

- **The project:** where the framework meets the standard by default, and where it does not.
- **Builders and certifiers:** which requirements mr-moqui meets for an application built on it, which the
  deployment's configuration or the application itself must meet, and tests to run against a deployment.

## Reading a chapter file

Each file is one ASVS chapter, with a table for each of its sections. A row is one requirement:

| Column | Holds |
| --- | --- |
| Requirement | The ASVS id with its version, `v5.0.0-<chapter>.<section>.<requirement>`, as the standard asks to cite it. |
| L | The requirement's level: 1, 2 or 3. A level 1 or 2 row whose requirement asks more at level 3 says so in its evidence. |
| Topic | What the requirement is about, in our words. The requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). |
| Status | One of the five below. |
| Evidence | For Framework, the control (a file and its function or rule); for Configuration, the setting by its conf selector; for Application, the framework's tool for it; for Gap, the [register](../../../plans/archive/Security-Review.md) entry, the `known_gap_` test or what was seen; for N/A, why. `(map)` marks evidence taken from an [attack surface map](../Attack-Surface.md) file and not checked again in code. |
| Proof | The existing test that shows a Framework status, or `to write: black-box` (a client spec can show it from outside) or `to write: in-process` (only a Rust test or framework spec can see it). |

A requirement met only in part takes the status of the part that is not met, and its evidence says what is met.

## Statuses

| Status | Meaning |
| --- | --- |
| Framework | Met by default, with no setting changed. |
| Configuration | Met when the deployer sets something; the setting is named. |
| Application | The builder's to meet; the framework's tool for it is named. |
| Gap | Not met today. |
| N/A | Does not apply to mr-moqui, with the reason. |

## The chapters

| Chapter | Requirements | Framework | Configuration | Application | Gap | N/A |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [V1 Encoding and Sanitization](V1-Encoding-and-Sanitization.md) | 30 | 19 | 2 | 3 | 1 | 5 |
| [V2 Validation and Business Logic](V2-Validation-and-Business-Logic.md) | 13 | 2 | 1 | 10 | 0 | 0 |
| [V3 Web Frontend Security](V3-Web-Frontend-Security.md) | 31 | 24 | 5 | 1 | 1 | 0 |
| [V4 API and Web Service](V4-API-and-Web-Service.md) | 16 | 11 | 2 | 1 | 0 | 2 |
| [V5 File Handling](V5-File-Handling.md) | 13 | 7 | 4 | 2 | 0 | 0 |
| [V6 Authentication](V6-Authentication.md) | 47 | 36 | 8 | 0 | 0 | 3 |
| [V7 Session Management](V7-Session-Management.md) | 19 | 14 | 2 | 3 | 0 | 0 |
| [V8 Authorization](V8-Authorization.md) | 13 | 7 | 0 | 5 | 1 | 0 |
| [V9 Self-contained Tokens](V9-Self-contained-Tokens.md) | 7 | 7 | 0 | 0 | 0 | 0 |
| [V10 OAuth and OIDC](V10-OAuth-and-OIDC.md) | 36 | 27 | 3 | 0 | 1 | 5 |
| [V11 Cryptography](V11-Cryptography.md) | 24 | 18 | 2 | 0 | 4 | 0 |
| [V12 Secure Communication](V12-Secure-Communication.md) | 12 | 4 | 5 | 0 | 3 | 0 |
| [V13 Configuration](V13-Configuration.md) | 21 | 14 | 4 | 0 | 3 | 0 |
| [V14 Data Protection](V14-Data-Protection.md) | 13 | 7 | 2 | 3 | 1 | 0 |
| [V15 Secure Coding and Architecture](V15-Secure-Coding-and-Architecture.md) | 21 | 12 | 3 | 4 | 2 | 0 |
| [V16 Security Logging and Error Handling](V16-Security-Logging-and-Error-Handling.md) | 17 | 13 | 4 | 0 | 0 | 0 |
| [V17 WebRTC](V17-WebRTC.md) | 12 | 12 | 0 | 0 | 0 | 0 |
| **All** | 345 | 234 | 47 | 32 | 17 | 15 |

## Running the proofs

The framework's proofs are in
[`runtime/components/base/framework/test/proofs/`](../../../runtime/components/base/framework/test/proofs), a spec
file for each ASVS chapter, each feature filed under the requirement its name starts with. They run in every `./moq
test-framework`, and alone:

```sh
moqui test-client framework --proofs --serve          # the project's run: a server with the test fixtures
MOQUI_TEST_PASSWORD=... moqui test-client framework --proofs --server https://erp.example.com --param user=auditor
```

Against a server the run did not start, the profile is *deployment*: no test fixture user signs in. A proof that needs
an account takes the one `--param user` names, with its password in `MOQUI_TEST_PASSWORD`; one that needs the
project's fixture data skips and says what it needs. Use a low-privilege account made for the run: a proof signs it in
and out, and the 6.3.2 proof tries one sign-in of the demo data's well-known account. The run writes `proofs.md` and
`proofs.json` into its output directory (`--out`): every row of this matrix with the run's proofs of it and their
result, to attach as evidence. The harness is described in [JS-Test-Client](../../dev/JS-Test-Client.md#security-proofs).

A Configuration row's proof checks the deployment's setting, so it runs only against a deployment and skips against
the project's server: the TLS proofs (4.4.1, 12.2.1, 12.2.2) need `--server https://<host>`, with the plain-http
address as `--param httpUrl=http://<host>[:port]` when it is not port 80, and 12.2.2 skips with `--insecure`. The
sign-in limit (6.3.1) is opt-in, since it gets the client's sign-ins limited for a minute: run it alone, once, with
`--spec V6Authentication --feature v5.0.0-6.3.1 --param bruteForce=yes`. The malware scan's (5.4.3) runs in both: the
project's server has a stand-in for a scanner, and a deployment is asked with the EICAR test file.

`./moq test-limits` runs the proofs of the limits on one client (2.4.1, 6.3.1, 15.3.4), and 13.4.5's refusal of
the status pages, against a test server of its own: web protection on, and a client that is not on loopback. They run
there as against any deployment, in the deployment profile. It runs nightly and in `./moq release-test`
([Build-Test](../../Build-Test.md#the-limits-on-one-client)).

PASS, the public application, and BOSS, the business applications, have their own matrices in their repositories:
[mr-pass ASVS matrix](https://github.com/moqui/mr-pass/blob/master/docs/ASVS-Matrix.md) and
[mr-boss ASVS matrix](https://github.com/moqui/mr-boss/blob/master/docs/ASVS-Matrix.md). A requirement the framework
meets is marked inherited there and links here.

The desktop and mobile apps are held to another standard, OWASP MASVS: [the clients' matrix](clients/README.md).

## The standard and its license

ASVS is © The OWASP Foundation and published under the [Creative Commons Attribution-ShareAlike 4.0
International](https://creativecommons.org/licenses/by-sa/4.0/) license. These files cite its requirement ids and
levels and link to it; they do not copy its text. Everything here is CC0, as the rest of mr-moqui.
