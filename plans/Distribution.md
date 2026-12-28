# Distribution of releases and models

How a release's files, and the AI models a server downloads, can come from more than one place: what was compared, what
was decided, and what was tried. Researched and built on December 28, 2026, after [OpenFace](https://openface.co)'s way
of keeping AI models (BitTorrent v2 swarms, HTTP web seeds, `HF_ENDPOINT` mirrors). How to use it is in
[Build-Test, Release archives](../docs/Build-Test.md#release-archives), [Downloads](../docs/Downloads.md#where-to-download)
and [Built-in models, A mirror](../docs/ai/Built-In-Models.md#a-mirror).

**State.** Built: the list of homes and its check, the torrents, `ml@download-endpoint`. Open, and the project owner's
to do: the second home itself (Cloudflare R2 at `downloads.moqui.org`: a subscription, a bucket, the domain, a token for
that bucket), its line in `docs/release-homes`, first in the list, and the release's key in `docs/release-signers`.
Until the second home is listed no torrents are made; until the key is there nothing can be signed. The steps for R2 are
in [Dogfood](Dogfood.md#dg9-the-group-server-rehearsals-and-cutover) (DG9 C), and the keys in
[Release-Checks §7](Release-Checks.md#7-signing-keys).

## What it is for

Nothing here saves money yet: GitHub states no limit on the bandwidth of releases, and the files of 0.1.0-rc2 (2.5 GB)
were each downloaded 2 to 9 times in their first 8 days. It is for redundancy: the release files, moqui.org (GitHub
Pages) and the page of the release's key are all on GitHub. A cost would come with moqui.org serving releases itself
([Dogfood](Dogfood.md)), which a home of their own avoids; Smithy could not hold them today (a run's artifact attached
to a release is held to 256 MiB).

## Decisions

| | Decision | Why |
|---|---|---|
| DI1 | A second plain HTTPS home first, on Cloudflare R2, at an address of the project's own (the owner's, 2026-12-28) | A web seed is an ordinary HTTPS copy, and everyone can use it. No charge for traffic; 10 GB free (three releases), then about $0.05 a month for each further one. The Internet Archive (free, a torrent of its own, slower) is a possible third |
| DI2 | `docs/release-homes` is the one list; `--check-homes`, the torrents and the demo server's build read it | A home is added or moved in one line |
| DI3 | Uploading stays by hand, with `curl` | It is one loop at a release. No tool here uses a forge's API |
| DI4 | One torrent a file (the owner's choice to make torrents, 2026-12-28), hybrid v1 and v2, no tracker, no magnet links | v2 alone shuts out Transmission, aria2, rqbit and WebTorrent. A torrent of several files needs padding in a hybrid, which Transmission and aria2 do not handle. A magnet link cannot start in the common clients without a peer |
| DI5 | Torrents only with a second home | With GitHub alone a torrent adds no address, and in libtorrent a slow download can stop for good (below) |
| DI6 | The torrents are under the signed `SHA256SUMS`, which vouches for the files; made by our own code, about 200 lines, on the `sha1` and `sha2` crates | No new crate. It is held to libtorrent's bytes by its tests |
| DI7 | `ml@download-endpoint` lets an operator name a mirror for models, https only and with no credentials (the owner's, 2026-12-28); one that does not read stops downloads | The SHA-256 pins hold whatever the host. The project still hosts none (D15 of [Machine-Learning](archive/Machine-Learning.md)) |

**Not taken:** serving an `HF_ENDPOINT` mirror from MR Moqui (306 GB that Hugging Face serves free, and D15); a BitTorrent
client in the server (a large dependency and a port open to everyone, for what any client does); Metalink (curl removed
it in 2021); OpenFace's own programs (18 days old when read, by maintainers who do not say who they are, and for Hugging
Face repositories only; its catalogue has 16 of the 22 repositories our model catalogue uses).

## What was tried

In a Debian 13 container, 0.1.0-rc2's files, with DHT, peer exchange and local discovery off, so that only the web seeds
served.

| | aria2 1.37.0 | Transmission 4.1.0 beta 2 | libtorrent 2.0.11 |
|---|---|---|---|
| v1 and hybrid, the 14 MB ML helper, from GitHub | whole | whole | whole |
| Hybrid, the 1 GB source archive, from GitHub | whole | whole | whole |
| Our own maker's torrents of three of the files, from GitHub | whole | whole | whole |
| Slow, from a stand-in for GitHub: a home that redirects to links that end after 20 seconds | whole, in one request | whole | **stops for good** |
| The same with a home that answers directly beside it | whole | whole | whole |

- libtorrent (qBittorrent, Deluge) keeps the redirect's target for the session, and drops a seed that answers 403. A fix
  was proposed upstream (arvidn/libtorrent pull request 9387) and was in no release on December 28.
- GitHub's own links are good for an hour or less, but are checked only for a file that is not in its cache. The
  source archive, downloaded shortly before, was still served by a link 96 seconds past its end, and by a new one with its
  time and signatures altered. Of seven older Moqui files, six refused an altered link (403, or 618) until a good one had
  brought the file into the cache, and answered it after that. So the stop above can come with GitHub alone, for a file
  few people download, and does not always; it was not seen with GitHub itself.
- Transmission with its own download speed limit set stopped at 91 to 94% in each local run, v1 and hybrid, redirecting
  and not; slowed by the server instead it finished every one, as the table has it. Its run with both homes asked for its
  last part before a link ended, so only the redirecting home alone shows it past that.
- The maker's torrents of the source archive and the ML helper are byte for byte libtorrent's. All seven take 3.5
  seconds.
- The upload loop of Build-Test was run against a local S3 server (versitygw): each file arrived whole, and a second run
  replaced nothing (412). It has not been run against R2.

## Next

- With R2 there: upload the next release candidate, run `--check-homes`, try a torrent with GitHub's address left out, and
  build the demo server from R2 alone. R2's answer to a `Range` request at a domain of one's own was not tried.
- moqui.org's Get page: links to both homes and the key's fingerprint, when 0.1.0 is out.
