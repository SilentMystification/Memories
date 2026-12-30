# Releasing

There are three tracks. A change goes through them in this order.

| | Alpha | Beta | Release |
|---|---|---|---|
| Comes from | a push to any other branch | a push to `beta/...` | a merged pull request from `beta/...` into `main`, or a push of the owner to `main` |
| Who decides | nobody, it happens by itself | whoever develops, without asking | the owner, by merging |
| Tests | run beside the build, and stop nothing | run beside the build, and stop nothing | all have to pass |
| Where it is | "Artifacts" of the run, for 7 days | releases page, marked "Pre-release" | releases page, marked "Latest" |
| Version | `0.4.2-57` | `0.4.2` | `0.5.0` |
| Systems | Windows, Linux, Android | also macOS and iOS | also macOS and iOS |
| Workflow | `alpha.yml` | `ci.yml` | `ci.yml`, and `tests.yml` |

## Versions
`packaging/version.sh` works them out from the tags on GitHub. Nobody writes them by hand.
- The first number stays 0 until the program is finished.
- The second one goes up with each release: after the betas `0.4.1`, `0.4.2` and so on comes the release `0.5.0`, and then the beta `0.5.1`.
- The third one goes up with each beta.
- An alpha has the number of the next beta, a dash, and the number of its build, which never goes back.

So every version counts as newer than those before it, for the updater and for Android. To go to 1.0, raise `version` in `Cargo.toml`.

## Notes
Each beta and release tells what is new, from `CHANGES.md`. Add a line there in the same commit as the feature or fix; the rules are at the top of the file. A beta shows the lines that are new since the last version, and a release those since the last release. To see them before: `packaging/notes.sh v0.4.1`.

## Tests
Only a release waits for tests. For alphas and betas a build that compiles is a build. The tests run beside it, in a workflow of their own, `tests.yml`: GitHub tells by e-mail and with a red cross when one fails. Correct it then, and do not collect them until the release. It runs
- for a push to any branch,
- by itself for a pull request into `main`,
- once more after the merge, before the release is published,
- by hand for any branch: Actions, "Tests", "Run workflow". GitHub offers this once the file is on `main`.

## Alpha
Push a branch with any name that does not begin with `beta/`:

    git push origin HEAD:my-change

A newer push to the same branch stops the build of the one before. Changes to `.md` files alone build nothing.

## Beta
Name the branch after the release that it leads to, and push whatever is worth trying:

    git push origin HEAD:beta/0.5

That is all. A few minutes later the pre-release is on the releases page. macOS and iOS are added when GitHub has a Mac free. Before pushing, run the tests of what was changed (`packaging/test.sh viewer engine`, for example): the pre-release does not wait for those on GitHub.

A push replaces the build of the push before, if that is not published yet. To take a bad beta back, push a better one. Do not delete tags: their numbers would be used again.

## Release
1. Run `packaging/test.sh`, and check "What is not verified" in `handoff.md`.
2. If the format of the catalog has changed, the new one needs a library in `crates/catalog/tests/formats`. The tests say so.
3. Open the pull request: `gh pr create --base main --head beta/0.5`. All tests run on Windows, Linux and macOS, and the app is started on emulated phones.
4. The owner merges it when everything has passed. **Nobody else does, and no assistant does it for them.**
5. The tests run once more on Windows and Linux, and if all pass, `v0.5.0` is published. If one fails, nothing is: correct it on the beta branch and open the next pull request. The updater offers it to everybody.
6. The next beta begins from `main`: `git push origin origin/main:refs/heads/beta/0.6`, with the next change.

A fix for a release that is out takes the same way: a beta with only that fix, and a pull request.

## What makes sure of it
- `ci.yml` fails for a pull request into `main` that does not come from `beta/...` of this repository.
- That pull request also fails if `CHANGES.md` has nothing new, or lines that are too long.
- The owner may push to `main` directly. That releases as well, and only if all tests pass.
- A release needs lint, all tests on Windows and Linux, and the builds for Windows, Linux and Android. macOS and iOS are added later, because GitHub often has none free for hours.
- The program itself only offers alphas and betas to those who chose them in the settings, under "New Versions". Everybody begins with releases.

## The updater
The program looks for a new version at each start and once a day. The notice and the settings have two switches: not to be told about this version again, and not about future ones. With the second one, the program only asks GitHub when the user presses the button.

Settings, "New Versions": Release, Beta or Alpha.
- **Release** asks for the latest release, **Beta** also for pre-releases. Both are installed by the program.
- **Alpha** also looks at the artifacts. GitHub gives their files only to those who are signed in, so the program opens the page of the build in the browser. Once they are older than a week there are none, and it says so.
- Going back to a calmer track installs nothing older. The next version of that track comes when it is newer.
- **Android**: the program downloads the APK, compares it with the hash in `memories-android.apk.txt` of the release, backs up the library, and hands the file to the installer of Android, which asks the user. This needs Android 10 or later. On older ones, and for alphas, the browser opens. An APK from any track can be installed over any older one, because all have the same key.
- **iOS** lets no program install itself. The program tells that there is a new version, and opens its page.
