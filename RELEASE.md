# Releasing Altify MP

The checklist for one release. Replace `0.1.0` with the version you release. The remote `origin`
is `Altify-Developing/altify-mp`.

Commands below use `$env:RELEASE_WORK`: the maintainer's release folder, which holds
`tools\licences-report.py` (the script that writes THIRD-PARTY.md from `cargo metadata` and
`cargo tree`) and the worktrees of the four repositories. Set it first, for example
`$env:RELEASE_WORK = "D:\release"`.

## 1. Live checks that must pass first

Use the DLL CI or `cargo build --release --locked` made from the commit you will tag, and the
trainer version you name in the changelog. Write each result into TESTLOG.md (date, build, what
was seen) and the changelog entry.

1. **Menu > Plugins** shows `Altify MP  0.1.0 (protocol 5)`.
2. **Two real players on two PCs** (never done so far): one hosts with `/host`, the other joins
   with `/join <pass>`, first on one network, then over the internet from another network. Both
   see each other walk, drive, emote and chat; `/players` shows `direct` or `relay` with a round
   trip. Note which path each try took.
3. **A 30 minute soak of the build you tag** (open in TESTLOG.md): host plus 3 to 7 bots
   (`altify-mp-bot`, 127.0.0.1 only), no `error` or `panic` lines, `/players` steady.
4. **Pass rules:** `/host` alone makes a five word pass; `/host 12345678` is refused; a wrong pass
   gets no place.
5. **Version mismatch:** a player or bot with the previous protocol is told who has to update (or,
   from protocol 4 to 5, finds no host).
6. **Kick and a full party:** `/kick <name>` removes the player; an eighth joiner is told the party
   is full.
7. **`relay_only=1`:** a joiner with it shows `relay` in `/players`.
8. **Leave and unload:** `/leave` on the host ends the party for everyone; unloading the trainer
   with a party running deletes every puppet and leaves no error lines.

Known open items that do not block a release but must stay written down (README Status,
CHANGELOG): armed puppets fall behind now and then, some shots do not show as fired, driving a
shared car together is not synced, clothes across body models, the unexplained crash with seven
story puppets (capped at 3), a self hosted relay is untested.

## 2. Checks on the source

```powershell
git switch release-prep            # or the branch you release from
cargo test --release --locked      # the network tests bind 127.0.0.1 only
cargo build --release --locked
cargo clippy --release --locked
python $env:RELEASE_WORK\tools\licences-report.py . THIRD-PARTY.md "Altify MP"
git status                         # THIRD-PARTY.md must be unchanged, or commit the new list
```

The generated THIRD-PARTY.md drops the hand written "Notes on the crates above" section at its
end: put it back if the list is regenerated, and check that `webpki-roots` (CDLA-Permissive-2.0) is
still the only crate outside MIT, Apache-2.0, BSD, ISC, Zlib, Unicode and MPL-2.0 that is compiled
into the DLL.

Then:

- `Cargo.toml` `version` is the one you release (CI refuses a tag that does not match it).
- If the wire format changed, `proto::VERSION` went up, the text in `src/lib.rs` (`version_text!`)
  says the same number (a test checks it), and the changelog says that every player must update.
- `CHANGELOG.md`: move the entries from `## [Unreleased]` into `## [0.1.0] - YYYY-MM-DD` with
  today's date, and update the two links at the bottom.

## 3. Merge, tag and push

```powershell
git switch main
git merge --ff-only release-prep
git tag -a v0.1.0 -m "Altify MP 0.1.0 (protocol 5)"
git -c credential.helper=manager push origin main
git -c credential.helper=manager push origin v0.1.0
```

Pushes that change `.github/workflows/` need the Git Credential Manager
(`-c credential.helper=manager`): the `gh` token has no `workflow` scope and GitHub refuses them.

## 4. Let CI make the draft, then publish

The tag starts `.github/workflows/build.yml`. Its `release` job checks that the tag matches
`Cargo.toml`, takes the `## [0.1.0]` section of CHANGELOG.md as the text, and makes a **draft**
release with `altify_mp.dll` and `SHA-256SUMS.txt`.

```powershell
gh run list -R Altify-Developing/altify-mp --workflow build.yml --limit 3
gh run watch -R Altify-Developing/altify-mp <run id>
gh release view v0.1.0 -R Altify-Developing/altify-mp
gh release download v0.1.0 -R Altify-Developing/altify-mp -D $env:RELEASE_WORK\rel-check-mp
certutil -hashfile $env:RELEASE_WORK\rel-check-mp\altify_mp.dll SHA256
gh release edit v0.1.0 -R Altify-Developing/altify-mp --draft=false --latest
```

Before `--draft=false`: the hash matches `SHA-256SUMS.txt`, the text reads right, and the release
names the trainer version it needs.

## 5. After the release

- Add an empty `## [Unreleased]` section to CHANGELOG.md if it is gone.
- Tell players that everyone in a party updates together when the protocol changed.
