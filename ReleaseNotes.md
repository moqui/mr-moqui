# MR Moqui Release Notes

## Release 0.1.0 - Not Yet Released

MR Moqui 0.1.0 is the first release of the Moqui Framework rebuilt in Rust. The XML artifacts of Moqui Java
(entities, services, screens and forms, ECA rules and data files) run on a Rust runtime, with JavaScript for scripts
and templates and an embedded Postgres, in one binary that serves the web client, the terminal UI and the desktop and
Android apps. It is released with the MR series of components, each at 0.1.0: mr-mantle, mr-marble, mr-boss, mr-pass,
and mr-l10n, and the mr-gpl-helper program.

What this release includes is recorded in these files, starting with the README's feature overview:

- [README.md](README.md): what MR Moqui is; [What is in the framework](README.md#what-is-in-the-framework), the
  feature overview with a link to each feature's guide; the [applications](README.md#applications); and what changed
  on purpose from Moqui Java ([Significant redesigns](README.md#significant-redesigns))
- [docs/README.md](docs/README.md): the index of the reference guides, one for each built feature
- [docs/dev/Moqui-Java-Migration.md](docs/dev/Moqui-Java-Migration.md): moving a Moqui Java deployment or component,
  with the component and repository renames
- [docs/Run-Deploy.md](docs/Run-Deploy.md) and [docs/Build-Test.md](docs/Build-Test.md): running and deploying it;
  building it, its packages and their features, and its tests
- [docs/security/proofs/README.md](docs/security/proofs/README.md): where the framework stands against OWASP ASVS 5.0,
  requirement by requirement, with the proofs that show it
- [plans/README.md](plans/README.md): the index of the designs; [plans/archive/](plans/archive/) holds the design of
  each built feature
- [plans/Remaining-Work.md](plans/Remaining-Work.md), [plans/Testing-Needed.md](plans/Testing-Needed.md) and
  [plans/Future-Plans.md](plans/Future-Plans.md): what is not in this release, the testing still to do, and what
  comes after it
- [docs/Downloads.md](docs/Downloads.md#check-what-you-downloaded): what you can verify of a download, its checksum and
  the release key's signature over the checksums
- [SECURITY.md](SECURITY.md): reporting a vulnerability, from this release on privately to the Board
- [AUTHORS.md](AUTHORS.md) and [LICENSE.md](LICENSE.md): the contributors' signatures, and CC0 1.0 with a Grant of
  Patent License

### Earlier Releases

MR Moqui continues Moqui Java, [moqui-framework](https://github.com/moqui/moqui-framework) and
[moqui-runtime](https://github.com/moqui/moqui-runtime), whose releases to 4.0 are in moqui-framework's
[ReleaseNotes.md](https://github.com/moqui/moqui-framework/blob/master/ReleaseNotes.md).
