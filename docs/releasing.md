# Releasing

## Publishing an update entry

The app checks `appcast.xml` on the `main` branch of this repository
(`updater::APPCAST_URL`) when the user chooses **Check for Updates…** (app menu after
About on macOS, Help menu elsewhere, or Settings › Updates › Check Now), and on launch at
most once a day when **Automatically check for updates** is on. It never installs anything:
it shows the version and release notes and opens the download in the browser.

To publish a release:

1. Bump `version` in `Cargo.toml` (for example `3.5.0`, or `3.6.0-beta.1` for a beta). The
   running version is `CARGO_PKG_VERSION`, so the feed only offers versions newer than it.
2. Build and upload the downloads (for example to a GitHub release tagged `v3.5.0`).
3. Add an `<item>` at the top of the channel in `appcast.xml` and merge it to `main`:

```xml
<item>
  <title>Version 3.5</title>
  <pubDate>Fri, 01 Jan 2027 12:00:00 +0000</pubDate>
  <sparkle:version>3.5.0</sparkle:version>
  <sparkle:shortVersionString>3.5.0</sparkle:shortVersionString>
  <sparkle:releaseNotesLink>https://github.com/aagedal/Aagedal-Photo-Agent-rs/releases/tag/v3.5.0</sparkle:releaseNotesLink>
  <description><![CDATA[
    <ul><li>What changed, in a sentence or two each.</li></ul>
  ]]></description>
  <enclosure url="https://github.com/.../Aagedal-Photo-Agent-3.5.0-macos-aarch64.dmg"
             sparkle:os="macos" apa:arch="aarch64" length="123456789"
             type="application/x-apple-diskimage"/>
  <enclosure url="https://github.com/.../Aagedal-Photo-Agent-3.5.0-macos-x86_64.dmg"
             sparkle:os="macos" apa:arch="x86_64"/>
  <enclosure url="https://github.com/.../Aagedal-Photo-Agent-3.5.0-windows-x86_64.msi"
             sparkle:os="windows" apa:arch="x86_64"/>
  <enclosure url="https://github.com/.../Aagedal-Photo-Agent-3.5.0-linux-x86_64.tar.gz"
             sparkle:os="linux" apa:arch="x86_64"/>
</item>
```

How the app reads an item:

- **Version**: `sparkle:shortVersionString` (else `sparkle:version`) is compared with the
  running version. Numbers compare numerically (`3.10` > `3.9`); a pre-release suffix sorts
  before its release (`3.5.0-beta.2` < `3.5.0`). Only the newest item counts.
- **Channel**: an item with `<sparkle:channel>beta</sparkle:channel>` is offered only to
  pre-release builds (a version with a `-beta.`/`-rc.` suffix), like SwiftUI's Sparkle setup.
- **Download**: the `<enclosure>` whose `sparkle:os` (`macos`, `windows`, `linux`; missing means
  `macos`, as in Sparkle) and `apa:arch` (`aarch64`, `x86_64`, `universal`; missing means
  `universal`) match the running build. An exact CPU match wins over `universal`. With no
  match, the app opens `sparkle:releaseNotesLink`, else `<link>`, else the Releases page.
- **Release notes**: `<description>` (HTML), shown as plain text.
- `sparkle:minimumSystemVersion` and EdDSA signatures are ignored: nothing is installed
  automatically.

The `apa:` prefix must be declared on `<rss>`:
`xmlns:apa="https://github.com/aagedal/Aagedal-Photo-Agent-rs/appcast"`.

Keep the newest item first and leave the older items in place. `cargo test` parses the
checked-in `appcast.xml` (`updater::tests::the_sample_appcast_parses`) and expects a build from
the same tree to be up to date, so list the version you are releasing in the feed in the same
commit that bumps `Cargo.toml`.
