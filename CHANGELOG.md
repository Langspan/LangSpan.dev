# Changelog

## [0.76.0](https://github.com/Langspan/LangSpan.dev/compare/v0.75.0...v0.76.0) (2026-12-26)


### Features

* an agent knows its own folder before its first change ([#2027](https://github.com/Langspan/LangSpan.dev/issues/2027)) ([8293580](https://github.com/Langspan/LangSpan.dev/commit/8293580b5cbc3c19effad732eb50014681cd21f0))


### Bug fixes

* a new project at an old path no longer gets the old project's folders ([#2024](https://github.com/Langspan/LangSpan.dev/issues/2024)) ([7878656](https://github.com/Langspan/LangSpan.dev/commit/7878656d492fcde199f168824b4095f1c06b8d0c))
* the status line counts an agent in its own folder once ([#2023](https://github.com/Langspan/LangSpan.dev/issues/2023)) ([1aced5c](https://github.com/Langspan/LangSpan.dev/commit/1aced5ca98cc6e6c6975b12bc39900ac4539a73b))


### Build and dependencies

* **deps:** SQLite 3.55.0 through rusqlite 0.44.0, and tree-sitter 0.27.3 ([#2021](https://github.com/Langspan/LangSpan.dev/issues/2021)) ([f4f1c2e](https://github.com/Langspan/LangSpan.dev/commit/f4f1c2e753eb352981780118d3e9d7cdd99e1e63))

## [0.75.0](https://github.com/Langspan/LangSpan.dev/compare/v0.74.4...v0.75.0) (2026-12-26)


### Features

* an agent waits for the check of its own commit before it ends ([#2017](https://github.com/Langspan/LangSpan.dev/issues/2017)) ([04a4d7b](https://github.com/Langspan/LangSpan.dev/commit/04a4d7b96e081525a91fc9dd3e2e8256ada8d612))


### Bug fixes

* a clash settled with a merge brings the whole work to main ([#2018](https://github.com/Langspan/LangSpan.dev/issues/2018)) ([dbd8ecd](https://github.com/Langspan/LangSpan.dev/commit/dbd8ecde6b5c6b25a92a3a24689627ce011dbbdd))
* a merge or branch switch is reported with all of its files ([#2016](https://github.com/Langspan/LangSpan.dev/issues/2016)) ([317f4f6](https://github.com/Langspan/LangSpan.dev/commit/317f4f63aa88bf2fabb87a01a78b494ace2be4c2))
* **ci:** the build watchdog of the gate checks leaves no process behind ([#2019](https://github.com/Langspan/LangSpan.dev/issues/2019)) ([21528c8](https://github.com/Langspan/LangSpan.dev/commit/21528c832cd8fccdbc5196766f8a8feab9ace1b6))
* clearer words when a commit takes nothing, and other finds from daily use ([#2011](https://github.com/Langspan/LangSpan.dev/issues/2011)) ([c434e0a](https://github.com/Langspan/LangSpan.dev/commit/c434e0afc33c875071212791cb8e68e5b96b0009))


### Build and dependencies

* **deps:** bump rmcp, tree-sitter-c-sharp, tokio, toml and sha2 ([#2013](https://github.com/Langspan/LangSpan.dev/issues/2013)) ([673f805](https://github.com/Langspan/LangSpan.dev/commit/673f805adf27f525d6279dbe9ea079aa8374d336))

## [0.74.4](https://github.com/Langspan/LangSpan.dev/compare/v0.74.3...v0.74.4) (2026-12-26)


### Bug fixes

* a recorded decision never keeps a secret, and rules from comments are checked ([#1999](https://github.com/Langspan/LangSpan.dev/issues/1999)) ([799c8e4](https://github.com/Langspan/LangSpan.dev/commit/799c8e46b768dbb3fa2f1b758e31d15c62b480a8))
* the first Claude Code session after setup can work in its own folder ([#1997](https://github.com/Langspan/LangSpan.dev/issues/1997)) ([81a911e](https://github.com/Langspan/LangSpan.dev/commit/81a911e64c63097bfae0ded7ef92e867147d2dd6))
* work an ended agent left behind is told, and commands do what was typed ([#1998](https://github.com/Langspan/LangSpan.dev/issues/1998)) ([fc0b2f0](https://github.com/Langspan/LangSpan.dev/commit/fc0b2f0a343d05b272f07087ff4589ba58039498))

## [0.74.3](https://github.com/Langspan/LangSpan.dev/compare/v0.74.2...v0.74.3) (2026-12-26)


### Bug fixes

* an agent hears once that landing is off ([#1990](https://github.com/Langspan/LangSpan.dev/issues/1990)) ([f0d81b1](https://github.com/Langspan/LangSpan.dev/commit/f0d81b179b1f194293220dd6c467337109b609d9))
* an agent in Codex's sandbox can see and commit its own changes ([#1993](https://github.com/Langspan/LangSpan.dev/issues/1993)) ([2bc44a5](https://github.com/Langspan/LangSpan.dev/commit/2bc44a55a142ac83f22330a62780189d5932a547))

## [0.74.2](https://github.com/Langspan/LangSpan.dev/compare/v0.74.1...v0.74.2) (2026-12-25)


### Bug fixes

* a turn in your folder stays with a working agent and leaves an interrupted one ([#1986](https://github.com/Langspan/LangSpan.dev/issues/1986)) ([95cd2af](https://github.com/Langspan/LangSpan.dev/commit/95cd2afdcfccac5105fe4c1b77f1545a641f2f35))
* an automatic start of landing never undoes what you chose meanwhile ([4856b42](https://github.com/Langspan/LangSpan.dev/commit/4856b42ead68973d36d0b69ac886fd3d427b557e))


### Performance

* sessions that start together share one look at the checkout ([4856b42](https://github.com/Langspan/LangSpan.dev/commit/4856b42ead68973d36d0b69ac886fd3d427b557e))

## [0.74.1](https://github.com/Langspan/LangSpan.dev/compare/v0.74.0...v0.74.1) (2026-12-25)


### Bug fixes

* an interface change is told once, not at every edit of a file that uses it ([#1982](https://github.com/Langspan/LangSpan.dev/issues/1982)) ([a671615](https://github.com/Langspan/LangSpan.dev/commit/a67161548ba4441c29c9af445bd7df37636d4ac3))

## [0.74.0](https://github.com/Langspan/LangSpan.dev/compare/v0.73.0...v0.74.0) (2026-12-25)


### ⚠ BREAKING CHANGES

* Codex is set up with one more folder it may write to, and asks you for it once. Agents no longer share your folder after setup.

### Features

* every agent works in its own copy, and where none can be made they take turns ([#1978](https://github.com/Langspan/LangSpan.dev/issues/1978)) ([c82f461](https://github.com/Langspan/LangSpan.dev/commit/c82f46164aa4b7fb0d3abc6bb14c7f6d0c6f4298))

## [0.73.0](https://github.com/Langspan/LangSpan.dev/compare/v0.72.0...v0.73.0) (2026-12-25)


### Features

* agents keep their files over a restart, and large projects are scanned without reading every file ([#1975](https://github.com/Langspan/LangSpan.dev/issues/1975)) ([0405b52](https://github.com/Langspan/LangSpan.dev/commit/0405b52280b927b14932375fd1bfa70d2b15f26b))

## [0.72.0](https://github.com/Langspan/LangSpan.dev/compare/v0.71.0...v0.72.0) (2026-12-25)


### ⚠ BREAKING CHANGES

* The coordinator speaks protocol version 12 only. The requests `forget_told`, `interface_shown` and `status_line` are gone. A store of 0.71.0 goes on, but 0.71.0 can't open it afterwards. The index is rebuilt once.

### Features

* an agent hears of a change to any file it has read ([#1965](https://github.com/Langspan/LangSpan.dev/issues/1965)) ([fb4733e](https://github.com/Langspan/LangSpan.dev/commit/fb4733e6574990302df0d84d44c35441322cdbab))
* an agent's commit stops before it takes your uncommitted files ([#1971](https://github.com/Langspan/LangSpan.dev/issues/1971)) ([65650bb](https://github.com/Langspan/LangSpan.dev/commit/65650bb0152b9457ebc522e6cf824a26373052df))
* an upgrade finishes by itself, and agents hear what LangSpan missed ([#1962](https://github.com/Langspan/LangSpan.dev/issues/1962)) ([f5ae367](https://github.com/Langspan/LangSpan.dev/commit/f5ae3676b1de0d2142034379ad83c35630ff5d8a))
* finished work lands from all four tools ([#1974](https://github.com/Langspan/LangSpan.dev/issues/1974)) ([ad8cde9](https://github.com/Langspan/LangSpan.dev/commit/ad8cde91cb422e6061a445d0fbd5b0f8c09c7088))


### Bug fixes

* a rename that breaks another agent is held on a busy machine, and uninstall leaves nothing behind ([#1973](https://github.com/Langspan/LangSpan.dev/issues/1973)) ([4310602](https://github.com/Langspan/LangSpan.dev/commit/4310602c275631c825c869a4a7b8d1a66e5e269c))
* **codex:** a question for permission is not called an unchecked change ([#1972](https://github.com/Langspan/LangSpan.dev/issues/1972)) ([d3c6128](https://github.com/Langspan/LangSpan.dev/commit/d3c612809a5c0a055b4dc5dd12ebfe915fd2ac58))
* **install:** macOS scans a new program during the install, and a release is tried as an update ([#1963](https://github.com/Langspan/LangSpan.dev/issues/1963)) ([a6e7869](https://github.com/Langspan/LangSpan.dev/commit/a6e78692d55117b4ecf7c4e197e0fc1e009d0943))
* **install:** the installer leaves no waiting process behind ([#1966](https://github.com/Langspan/LangSpan.dev/issues/1966)) ([f47bc6a](https://github.com/Langspan/LangSpan.dev/commit/f47bc6accc11ba595d83dcbf10ce733dc80eb62a))

## [0.71.0](https://github.com/Langspan/LangSpan.dev/compare/v0.70.0...v0.71.0) (2026-12-25)


### ⚠ BREAKING CHANGES

* `langspan check run` and `langspan hooks install` for a single project are gone. A store of an older format is set aside, not read; nothing in it is deleted. The coordinator speaks protocol version 11 only.
* one way to land, no interface of its own, a fifth less code ([#1955](https://github.com/Langspan/LangSpan.dev/issues/1955))
* the terminal UI, swarm start, the login service, Cursor, Hermes and native Windows support, the TypeScript client, sharing between computers and the commands listed in the pull request are gone.

### Features

* finished work goes in after one yes, and an upgrade replaces the old version ([#1959](https://github.com/Langspan/LangSpan.dev/issues/1959)) ([8c781f7](https://github.com/Langspan/LangSpan.dev/commit/8c781f7672e1584c8d308147e65f720d8f483b60))


### Performance

* **index:** scan idle checkouts and refresh the index only when something moved ([#1949](https://github.com/Langspan/LangSpan.dev/issues/1949)) ([cc76ecd](https://github.com/Langspan/LangSpan.dev/commit/cc76ecdaf865a8d863ac21afc47f0c5c108ee401))


### Refactoring

* one way to land, no interface of its own, a fifth less code ([#1955](https://github.com/Langspan/LangSpan.dev/issues/1955)) ([d412310](https://github.com/Langspan/LangSpan.dev/commit/d41231062c854151681f4113138ae1dfa9b93801))
* remove the terminal UI, the background service and what nobody uses ([e82c3cc](https://github.com/Langspan/LangSpan.dev/commit/e82c3cc5f93eb6a5b73f571e7b067960c28c2c29))

## [0.70.0](https://github.com/Langspan/LangSpan.dev/compare/v0.69.0...v0.70.0) (2026-12-23)


### Features

* **land:** land ready handoffs in one batch; refuse a lone land while they wait ([#1939](https://github.com/Langspan/LangSpan.dev/issues/1939)) ([28a929e](https://github.com/Langspan/LangSpan.dev/commit/28a929e3e87a8dae2a43b15722ade77ac53acd91))


### Bug fixes

* **hook:** end only a finished host session's own sessions ([#1943](https://github.com/Langspan/LangSpan.dev/issues/1943)) ([5bf5002](https://github.com/Langspan/LangSpan.dev/commit/5bf5002940944bf83c735ee200336ff717f7a304)), Refs [#1451](https://github.com/Langspan/LangSpan.dev/issues/1451)
* **npm:** forward a signal that arrives as the binary starts ([#1946](https://github.com/Langspan/LangSpan.dev/issues/1946)) ([4165d26](https://github.com/Langspan/LangSpan.dev/commit/4165d261a77b0d7eb70fa23d4256dad7f0f04cd8))

## [0.69.0](https://github.com/Langspan/LangSpan.dev/compare/v0.68.1...v0.69.0) (2026-12-21)


### Features

* **store:** snapshot every 50,000 events without deleting any, for a fast start ([#1929](https://github.com/Langspan/LangSpan.dev/issues/1929)) ([cc3f7ee](https://github.com/Langspan/LangSpan.dev/commit/cc3f7ee0e723e5e313ce6e3612678a31402e705f))


### Bug fixes

* **commit-shared:** record and run the gate on the integration tip land uses ([#1928](https://github.com/Langspan/LangSpan.dev/issues/1928)) ([50c7aae](https://github.com/Langspan/LangSpan.dev/commit/50c7aae3513e14a0d3637a2f42cab290de4b5ef5))
* **land:** say the local branch already contains the landed commit ([#1923](https://github.com/Langspan/LangSpan.dev/issues/1923)) ([277faa9](https://github.com/Langspan/LangSpan.dev/commit/277faa95b9b203f129f626c2070944a6c19eb55c))
* **ownership:** split concurrent appends by the journal's kept versions ([#1931](https://github.com/Langspan/LangSpan.dev/issues/1931)) ([da4e440](https://github.com/Langspan/LangSpan.dev/commit/da4e44033d1cb5564597b1dfaba96ff86f46f1f6))

## [0.68.1](https://github.com/Langspan/LangSpan.dev/compare/v0.68.0...v0.68.1) (2026-12-21)


### Bug fixes

* **land:** keep a named commit whose parent is already the tip ([#1919](https://github.com/Langspan/LangSpan.dev/issues/1919)) ([3ed8ddc](https://github.com/Langspan/LangSpan.dev/commit/3ed8ddccb621492232627d7676527e18c5c504c7)), Refs [#1883](https://github.com/Langspan/LangSpan.dev/issues/1883)

## [0.68.0](https://github.com/Langspan/LangSpan.dev/compare/v0.67.5...v0.68.0) (2026-12-21)


### Features

* **daemon:** log how long each startup phase took ([#1912](https://github.com/Langspan/LangSpan.dev/issues/1912)) ([b4f6584](https://github.com/Langspan/LangSpan.dev/commit/b4f6584b3b5201dbe64b8b2feebd2a9ca16025b7))
* **daemon:** start each daemon.log record with the time it was written ([#1906](https://github.com/Langspan/LangSpan.dev/issues/1906)) ([374fa16](https://github.com/Langspan/LangSpan.dev/commit/374fa165dcde8e0f295d32f2657ae1d88d3b74db))


### Bug fixes

* **liveness:** a refused process reading keeps its receipt ([#1917](https://github.com/Langspan/LangSpan.dev/issues/1917)) ([ab11097](https://github.com/Langspan/LangSpan.dev/commit/ab11097ea50d760daeb38301b57833710b986d06)), Fixes-main-red [#1611](https://github.com/Langspan/LangSpan.dev/issues/1611)
* **liveness:** an unchanged process reading writes no event or receipt ([#1913](https://github.com/Langspan/LangSpan.dev/issues/1913)) ([113283a](https://github.com/Langspan/LangSpan.dev/commit/113283ad1b2243fe54931563f9938dd7cbceb4ae))
* **shell:** a command that parses whole contests only the files it names ([#1910](https://github.com/Langspan/LangSpan.dev/issues/1910)) ([64bcad8](https://github.com/Langspan/LangSpan.dev/commit/64bcad8dc42f2cca5239d5359a087e77d68c4f1f))

## [0.67.5](https://github.com/Langspan/LangSpan.dev/compare/v0.67.4...v0.67.5) (2026-12-21)


### Bug fixes

* **land:** refuse past any unlanded commit, whoever made it ([aeea216](https://github.com/Langspan/LangSpan.dev/commit/aeea216a599715971963c39996fce99830c689ab))
* **shell:** an open or background run contests only while its process runs ([4cf93e0](https://github.com/Langspan/LangSpan.dev/commit/4cf93e0bb723922d7fe8f94baba130bc3df0537d)), Fixes [#1903](https://github.com/Langspan/LangSpan.dev/issues/1903)

## [0.67.4](https://github.com/Langspan/LangSpan.dev/compare/v0.67.3...v0.67.4) (2026-12-20)


### Bug fixes

* **land:** a parent already waiting to land is not left out ([ba16d08](https://github.com/Langspan/LangSpan.dev/commit/ba16d081a902fab9fb53e6193791abbebdbc0051)), Fixes-main-red [#1611](https://github.com/Langspan/LangSpan.dev/issues/1611), Fixes-main-red [#1608](https://github.com/Langspan/LangSpan.dev/issues/1608)

## [0.67.3](https://github.com/Langspan/LangSpan.dev/compare/v0.67.2...v0.67.3) (2026-12-20)


### Bug fixes

* **briefing:** say the index is partial once per session, not on every hook ([6e2cf6a](https://github.com/Langspan/LangSpan.dev/commit/6e2cf6ac5dbe1768fa51c55a694c4cf652d17fd6)), Refs [#1890](https://github.com/Langspan/LangSpan.dev/issues/1890)
* **commit-shared:** record the gate's pass so land reuses it ([#1894](https://github.com/Langspan/LangSpan.dev/issues/1894)) ([9203c7e](https://github.com/Langspan/LangSpan.dev/commit/9203c7e211bd3cc9775d10a3fd43b5bf60e615f7))
* **land:** move the local branch to the landed commit when the trees match ([#1895](https://github.com/Langspan/LangSpan.dev/issues/1895)) ([ebf0d10](https://github.com/Langspan/LangSpan.dev/commit/ebf0d1020da3bf4a8226de9ddc941b74765886ab))
* **land:** refuse a named commit past an unlanded one of your own ([#1889](https://github.com/Langspan/LangSpan.dev/issues/1889)) ([c2e0e90](https://github.com/Langspan/LangSpan.dev/commit/c2e0e90efa4e9bc77225b1469e7873b81d07fa2c))
* **land:** the gate's policy checkout holds only its policy ([#1892](https://github.com/Langspan/LangSpan.dev/issues/1892)) ([edc2e65](https://github.com/Langspan/LangSpan.dev/commit/edc2e655dcaf21c44a7848f32329015d8728cc73))

## [0.67.2](https://github.com/Langspan/LangSpan.dev/compare/v0.67.1...v0.67.2) (2026-12-20)


### Bug fixes

* **commit:** a handoff counts every file of the session's left, and a refused file key is named ([#1881](https://github.com/Langspan/LangSpan.dev/issues/1881)) ([c17273a](https://github.com/Langspan/LangSpan.dev/commit/c17273ab801f896c6f6bab79843d7dc94417a3d7))
* **doctor:** a failed scan names its root, the Git command and how to see Git's error ([#1879](https://github.com/Langspan/LangSpan.dev/issues/1879)) ([d11305a](https://github.com/Langspan/LangSpan.dev/commit/d11305a2ee19e3de42864ae1c1058f760e0d40e9))

## [0.67.1](https://github.com/Langspan/LangSpan.dev/compare/v0.67.0...v0.67.1) (2026-12-20)


### Bug fixes

* **doctor:** a coordinator older than this langspan is a FIX with its restart ([#1868](https://github.com/Langspan/LangSpan.dev/issues/1868)) ([b806a8a](https://github.com/Langspan/LangSpan.dev/commit/b806a8a89365a9e091035a00410d251f200cf6ac))

## [0.67.0](https://github.com/Langspan/LangSpan.dev/compare/v0.66.0...v0.67.0) (2026-12-20)


### Features

* **commit:** commit --shared takes named files whole, credits co-authors and gates the exact commit ([7752fae](https://github.com/Langspan/LangSpan.dev/commit/7752fae39302327770db4329bc8a89d464b749a0))


### Bug fixes

* **adopt:** check the ended session's process on each adoption; add commit --mine --handoff ([f034a73](https://github.com/Langspan/LangSpan.dev/commit/f034a736a6dd27654d64769a948d9dda5a5372de))
* **cli:** invalid UTF-8 arguments panic (exit 101) ([23cc25a](https://github.com/Langspan/LangSpan.dev/commit/23cc25a4b61af6cfc01f2757e1e6a18c23ca0410))
* **commit:** a co-author's later edit of lines commit --shared took commits normally ([89fffcf](https://github.com/Langspan/LangSpan.dev/commit/89fffcffa7a823f3e65b384eb11dfac99f137ee3))
* **commit:** commit --shared stages named files whole and budgets each step ([68005ab](https://github.com/Langspan/LangSpan.dev/commit/68005abb09d692c41f3312922752be4ec8b931a9))
* **commit:** pass the real HEAD to the commit guard and commit --mine ([10362ab](https://github.com/Langspan/LangSpan.dev/commit/10362ab3bf0b04c512892859f8da160796ef3ef0)), Refs [#1797](https://github.com/Langspan/LangSpan.dev/issues/1797)
* **commit:** review of commit --shared: slow gates, writes during the gate, adopt probes ([2444d92](https://github.com/Langspan/LangSpan.dev/commit/2444d9247ad34f4e1e4ecd029a997c93e5391f59))
* **detect:** ignore invalid Grok home overrides ([6969cf4](https://github.com/Langspan/LangSpan.dev/commit/6969cf4d801964de16a1bf3e3f478ae1119d164a)), Refs [#1856](https://github.com/Langspan/LangSpan.dev/issues/1856)
* **graph:** build the bundled SQLite optimized so doctor's test fits its limit ([eda8ebf](https://github.com/Langspan/LangSpan.dev/commit/eda8ebf306a2d1159025f40704a8412f0a1a5c29)), Refs [#1565](https://github.com/Langspan/LangSpan.dev/issues/1565)
* **liveness:** an adoption probe never overwrites an exit seen meanwhile ([11fca2b](https://github.com/Langspan/LangSpan.dev/commit/11fca2b3a7c0c4816341b315414dc192bf1ba094))
* **mcp:** answer an in-flight call when the coordinator dies ([eeb6253](https://github.com/Langspan/LangSpan.dev/commit/eeb6253eaac3ea7acde2be8652aeb51eb455f365))
* **npm:** forward signals from the shim to langspan ([#1863](https://github.com/Langspan/LangSpan.dev/issues/1863)) ([5581a78](https://github.com/Langspan/LangSpan.dev/commit/5581a78f5302502855fc1996c14df69048d0b991)), Refs [#1423](https://github.com/Langspan/LangSpan.dev/issues/1423)
* **tui:** a closed stdout pipe no longer panics the home screen ([3f6cfbc](https://github.com/Langspan/LangSpan.dev/commit/3f6cfbcff9d6488ec0640a8b3df5f72f3c44c136))
* **tui:** adapt welcome ribbons to light terminals and reflow cropped logos ([9a470fd](https://github.com/Langspan/LangSpan.dev/commit/9a470fd131ee49318ffee7efc68a3495f0b02b5e)), Refs [#1860](https://github.com/Langspan/LangSpan.dev/issues/1860)
* **tui:** build screen history in one constructor ([15d95e7](https://github.com/Langspan/LangSpan.dev/commit/15d95e7088401a8cf095e1cadfcb186e8ba9fae1))
* **tui:** highlight pending approvals missing from the roster ([9d20f2d](https://github.com/Langspan/LangSpan.dev/commit/9d20f2d02fa5b7f03220eee1ba0ec968adfb820e)), Refs [#1858](https://github.com/Langspan/LangSpan.dev/issues/1858)
* **tui:** keep scrolled logo rows out of the resized viewport ([6e38465](https://github.com/Langspan/LangSpan.dev/commit/6e384654ae581806bbf1dd436eb9d383434eb939)), Refs [#1862](https://github.com/Langspan/LangSpan.dev/issues/1862)
* **tui:** keep the 2 s grace when one dashboard read fails ([e7e6e29](https://github.com/Langspan/LangSpan.dev/commit/e7e6e2913d218cc6904f9ca234770904a1991592)), Refs [#1858](https://github.com/Langspan/LangSpan.dev/issues/1858)
* **tui:** keep welcome rows from repeating in scrollback on resize ([de58a07](https://github.com/Langspan/LangSpan.dev/commit/de58a0758e42eef912924fc5144ec11a15944f6c)), Refs [#1860](https://github.com/Langspan/LangSpan.dev/issues/1860)
* **tui:** preserve the scrolled welcome crop until resize ([d792c14](https://github.com/Langspan/LangSpan.dev/commit/d792c14952fed648fb1c6bba99ba577d9baaf41a)), Refs [#1860](https://github.com/Langspan/LangSpan.dev/issues/1860)
* **tui:** use the nearest xterm gray for the light slate ribbon ([6cffa75](https://github.com/Langspan/LangSpan.dev/commit/6cffa75ebcd70df2409acd0d98069080331bac70))


### Reverts

* fix(tui): keep the 2 s grace when one dashboard read fails (main red) ([#1864](https://github.com/Langspan/LangSpan.dev/issues/1864)) ([5b78542](https://github.com/Langspan/LangSpan.dev/commit/5b78542f54ff7bb82862ecf16123b0eb33b0b3b7))

## [0.66.0](https://github.com/Langspan/LangSpan.dev/compare/v0.65.2...v0.66.0) (2026-12-19)


### Features

* **tui:** align slash commands below the prompt ([a35477c](https://github.com/Langspan/LangSpan.dev/commit/a35477cbdc4f654d5be9975104a296229752626f))
* **tui:** bottom dialog and first-goal onboarding (spec points 4 and 6) ([#1852](https://github.com/Langspan/LangSpan.dev/issues/1852)) ([3d080e4](https://github.com/Langspan/LangSpan.dev/commit/3d080e4a7f97f5e72f909690f721423224309e71))
* **tui:** full-colour logo and tagline on the first screen (QA-LOGO) ([446adcd](https://github.com/Langspan/LangSpan.dev/commit/446adcd0e21e37a9a9762ba776efc66d91a9b5df))
* **tui:** full-colour logo and tagline on the first screen (QA-LOGO) ([441290e](https://github.com/Langspan/LangSpan.dev/commit/441290e6fa68a2e576e8cc9a4d4e08326dd6f08e))
* **tui:** pin the prompt and status bar below the event feed ([567fd9f](https://github.com/Langspan/LangSpan.dev/commit/567fd9f2abe5ae81dfc8938bf0042930f6da6095))
* **tui:** render the slash menu below the prompt in place of the status bar ([d604554](https://github.com/Langspan/LangSpan.dev/commit/d604554861f253e096da8a527580a4d9b9b502ec))
* **tui:** reserve coral for the mark, selection and cursor ([8b2fcc6](https://github.com/Langspan/LangSpan.dev/commit/8b2fcc6de860114f23c02954824976a7e8dcaece))
* **tui:** roster paging and batched events for the pinned status bar ([71f6955](https://github.com/Langspan/LangSpan.dev/commit/71f69559a941666a0e2f3f4707bab664cd325f72))


### Bug fixes

* **setup:** detect Grok Build on PATH during first run and setup ([8660d18](https://github.com/Langspan/LangSpan.dev/commit/8660d18ecc4762e5423d2a17592e6db379baf365)), Refs [#1848](https://github.com/Langspan/LangSpan.dev/issues/1848)
* **swarm:** accept the goal on the start card ([536b5fa](https://github.com/Langspan/LangSpan.dev/commit/536b5fafdf08517fff3ee29863606e86968207ff)), Refs [#1855](https://github.com/Langspan/LangSpan.dev/issues/1855)
* **swarm:** keep the picker open when Grok needs hooks ([e0ab80d](https://github.com/Langspan/LangSpan.dev/commit/e0ab80d66cfcd0c1ac067cf6a0e765a617ab7dcf)), Refs [#1854](https://github.com/Langspan/LangSpan.dev/issues/1854)
* **swarm:** say on the start card that the goal row takes typing ([d562db9](https://github.com/Langspan/LangSpan.dev/commit/d562db9412b96e3b1f1cdc54a5a03ffd3b083636))
* **tui:** give each follow-up send its own request id ([a15e658](https://github.com/Langspan/LangSpan.dev/commit/a15e658f80c73a1781cc310752151016f63eb608))
* **tui:** initialize the repaint flag in the test-only draw helper ([c9a22b4](https://github.com/Langspan/LangSpan.dev/commit/c9a22b4c42db5f51da2cecffcec459095d216f66))
* **tui:** keep unlisted commands and the exit prompt visible under the slash menu ([3bbef3a](https://github.com/Langspan/LangSpan.dev/commit/3bbef3a0436ca977dbc9b9ab40d73588323b0ff9))
* **tui:** pass the footer path directly to the label formatter ([45618e2](https://github.com/Langspan/LangSpan.dev/commit/45618e27072523f3650eb6f4ea283a327b84b6e6))
* **tui:** repaint the screen when the live area fills it ([7c3a801](https://github.com/Langspan/LangSpan.dev/commit/7c3a801d06101b8c97bf611cff53cd3d69f3afcf))
* **tui:** run setup on every goal confirm so stale Grok hooks are rewritten ([1159fff](https://github.com/Langspan/LangSpan.dev/commit/1159fffd4db9f09b05db9d7e7462d90fd9a8a6d2)), Refs [#1857](https://github.com/Langspan/LangSpan.dev/issues/1857)
* **tui:** use checked lookups for agent and host labels ([ac4292d](https://github.com/Langspan/LangSpan.dev/commit/ac4292dd3f8bb27711a07713e5abcb33c9f19e44))


### Reverts

* feat(tui): full-colour logo and tagline on the first screen (QA-LOGO) (main red) ([b28fa63](https://github.com/Langspan/LangSpan.dev/commit/b28fa639c1b9a254d0932ca096aa09670da449eb))

## [0.65.2](https://github.com/Langspan/LangSpan.dev/compare/v0.65.1...v0.65.2) (2026-12-19)


### Bug fixes

* **doctor:** bound event verification while indexing ([a3f5786](https://github.com/Langspan/LangSpan.dev/commit/a3f578618c345a9a0f2bfd2685eeba5b981f57dc)), Refs [#1834](https://github.com/Langspan/LangSpan.dev/issues/1834)
* **doctor:** name events verify while the event log is still chaining ([#1844](https://github.com/Langspan/LangSpan.dev/issues/1844)) ([9c49e32](https://github.com/Langspan/LangSpan.dev/commit/9c49e32d96d037967f916223b2ab2dc46d367604))
* **doctor:** treat deferred event-log verification as informational ([#1842](https://github.com/Langspan/LangSpan.dev/issues/1842)) ([469603a](https://github.com/Langspan/LangSpan.dev/commit/469603a98e1f55c9ce76bc8fd789c8aa2d6afd99)), Refs [#1834](https://github.com/Langspan/LangSpan.dev/issues/1834)
* **remote:** read link epochs after the status a pass acts on ([f249921](https://github.com/Langspan/LangSpan.dev/commit/f24992114ea50b8edc381fd7826fd3f4b17277f9)), Refs [#1838](https://github.com/Langspan/LangSpan.dev/issues/1838)
* **rename-callers:** verify dirty callers in bounded batches ([c583d1a](https://github.com/Langspan/LangSpan.dev/commit/c583d1afb3381d0aa301feb390788657d1b12a21)), Refs [#1833](https://github.com/Langspan/LangSpan.dev/issues/1833)
* **test-integrity:** diff against the merge base, not the main tip ([#1836](https://github.com/Langspan/LangSpan.dev/issues/1836)) ([4c08f4e](https://github.com/Langspan/LangSpan.dev/commit/4c08f4e67b509f5deb0f71f6f2c855e79a8e28d3))
* **test:** make the busy reader retry budget check deterministic ([6293015](https://github.com/Langspan/LangSpan.dev/commit/6293015a58338248e7ae8e88a509ffc7f0e3b289)), Refs [#1787](https://github.com/Langspan/LangSpan.dev/issues/1787)

## [0.65.1](https://github.com/Langspan/LangSpan.dev/compare/v0.65.0...v0.65.1) (2026-12-18)


### Bug fixes

* **core:** drop expired intents from check_write symbol answers ([6febe8c](https://github.com/Langspan/LangSpan.dev/commit/6febe8ce22fffe192541e876631fda0b6aa64841)), Refs [#1822](https://github.com/Langspan/LangSpan.dev/issues/1822)
* **core:** hide an agent's intent on the dashboard after its ttl ([45ccd98](https://github.com/Langspan/LangSpan.dev/commit/45ccd98b6470980d5cad9ee73fe5f9e98c43edb8)), Refs [#1823](https://github.com/Langspan/LangSpan.dev/issues/1823)
* **core:** omit expired leased intents from today open ([169731b](https://github.com/Langspan/LangSpan.dev/commit/169731bb06d09946970900fd9797248582d32a41)), Refs [#1826](https://github.com/Langspan/LangSpan.dev/issues/1826)
* **graph:** bound WAL growth between indexing batches ([909b9a2](https://github.com/Langspan/LangSpan.dev/commit/909b9a2e07430fc91418b892b1bc14504cf9d6fb)), Refs [#1830](https://github.com/Langspan/LangSpan.dev/issues/1830)
* **mcp:** honor intent deadlines in live activity ([6d4f1ba](https://github.com/Langspan/LangSpan.dev/commit/6d4f1baec75e0af8a840caeb53495a91e8d3c990)), Refs [#1824](https://github.com/Langspan/LangSpan.dev/issues/1824)
* **tui:** let Esc clear a draft or help before it interrupts a command ([fc4c3ad](https://github.com/Langspan/LangSpan.dev/commit/fc4c3ad482f9865d6ba9598ce92431edae44f867)), Refs [#1825](https://github.com/Langspan/LangSpan.dev/issues/1825)

## [0.65.0](https://github.com/Langspan/LangSpan.dev/compare/v0.64.1...v0.65.0) (2026-12-18)


### Features

* **intents:** optional lease on intents so claims expire unless renewed ([13f12e1](https://github.com/Langspan/LangSpan.dev/commit/13f12e10582cacbf0da86decf3e6163f6d9be8d1)), Refs [#1809](https://github.com/Langspan/LangSpan.dev/issues/1809)
* **tui:** align streamed output and show interruptible activity ([#1821](https://github.com/Langspan/LangSpan.dev/issues/1821)) ([a17ffac](https://github.com/Langspan/LangSpan.dev/commit/a17ffacf53e27e2fd1ee71ca39d8688bcde54444))


### Bug fixes

* **ci:** fetch full history for revert lane verification ([#1817](https://github.com/Langspan/LangSpan.dev/issues/1817)) ([1474ee8](https://github.com/Langspan/LangSpan.dev/commit/1474ee8c8da09ea0b0a1f872eaa280a0dbf71fe2))


### Reverts

* test(ci): [fire-drill] intentional red main on a ONE-WAY path 20261218-124309 ([#1811](https://github.com/Langspan/LangSpan.dev/issues/1811)) (main red) ([#1815](https://github.com/Langspan/LangSpan.dev/issues/1815)) ([0a2044a](https://github.com/Langspan/LangSpan.dev/commit/0a2044ab1f4a216489e0b62974bd9c7ea40adf8b))

## [0.64.1](https://github.com/Langspan/LangSpan.dev/compare/v0.64.0...v0.64.1) (2026-12-18)


### Bug fixes

* **ci:** run changed binaries' slow_ tests only in the full lane ([#1791](https://github.com/Langspan/LangSpan.dev/issues/1791)) ([bcea8b9](https://github.com/Langspan/LangSpan.dev/commit/bcea8b9b298dec8ed4cff31b6a50ab9c75428e19))
* **ci:** run the full lane for all ONE-WAY paths ([#1790](https://github.com/Langspan/LangSpan.dev/issues/1790)) ([754abb2](https://github.com/Langspan/LangSpan.dev/commit/754abb2850bfb7d7510e7b1b3af65ede71df21e7))
* **ci:** treat exact revert/&lt;sha8&gt; PRs like land/revert ones ([#1798](https://github.com/Langspan/LangSpan.dev/issues/1798)) ([bb0c477](https://github.com/Langspan/LangSpan.dev/commit/bb0c477dab411417db95d05838970c9332792788))
* **conformance:** validate session last_contact_wall_ms against boot and vector anchors ([55022c6](https://github.com/Langspan/LangSpan.dev/commit/55022c6cbadbf0ccc7e5f63278e3ed391de48fb7)), Refs [#1808](https://github.com/Langspan/LangSpan.dev/issues/1808)
* **freshness:** wait for the published editing lease to clear ([3a95f82](https://github.com/Langspan/LangSpan.dev/commit/3a95f824e20830da5ef14fa44d3975aa379e809f)), Refs [#1796](https://github.com/Langspan/LangSpan.dev/issues/1796)
* **hook:** order the late admission mark fixture around registration ([b0d1f8b](https://github.com/Langspan/LangSpan.dev/commit/b0d1f8b45529237ce383631b19acb6e08c2cd943)), Refs [#1771](https://github.com/Langspan/LangSpan.dev/issues/1771)
* **hooks:** preserve the guard answer when cancelling its watchdog ([#1789](https://github.com/Langspan/LangSpan.dev/issues/1789)) ([72ae5a2](https://github.com/Langspan/LangSpan.dev/commit/72ae5a243afcacb3c8c4f85a0b927d29937312be))
* **plan:** stop listing ended sessions' intents as live claims ([7b18a92](https://github.com/Langspan/LangSpan.dev/commit/7b18a9253714d9b533146b5ba3c21f467ff444ce)), Refs [#1805](https://github.com/Langspan/LangSpan.dev/issues/1805)
* **recordings:** name the user gui domain for a missing agent ([ade0e57](https://github.com/Langspan/LangSpan.dev/commit/ade0e57ff4a141f1b1385fe70e1d14136008d5f0)), Refs [#1807](https://github.com/Langspan/LangSpan.dev/issues/1807)
* **recordings:** report a missing LaunchAgent from the launchctl shim ([8950d91](https://github.com/Langspan/LangSpan.dev/commit/8950d912e27bab4c150c2158bd768799ff60959b)), Refs [#1802](https://github.com/Langspan/LangSpan.dev/issues/1802)
* **sessions:** expire dead sessions and release their claims ([#1786](https://github.com/Langspan/LangSpan.dev/issues/1786)) ([9b9beb0](https://github.com/Langspan/LangSpan.dev/commit/9b9beb0f466dabda72b993c853b59683df6b5f7e))
* **sessions:** preserve the idle interval across replay and restart ([#1799](https://github.com/Langspan/LangSpan.dev/issues/1799)) ([a77722f](https://github.com/Langspan/LangSpan.dev/commit/a77722f32ad7ee072da4c92b32358e6d2458b51e)), Refs [#1773](https://github.com/Langspan/LangSpan.dev/issues/1773)
* **swarm:** accept a HOME under /tmp on macOS (/private/tmp) ([91a6c55](https://github.com/Langspan/LangSpan.dev/commit/91a6c551bc5ba136e09ad02587d80a0b131e73e4)), Refs [#1783](https://github.com/Langspan/LangSpan.dev/issues/1783)
* **swarm:** workers run the launcher's own langspan binary ([#1784](https://github.com/Langspan/LangSpan.dev/issues/1784)) ([6d877d4](https://github.com/Langspan/LangSpan.dev/commit/6d877d46950dc5930b3e0176f70abfaa01011dba))
* **test:** verify busy hook retry spacing on a controlled clock ([#1788](https://github.com/Langspan/LangSpan.dev/issues/1788)) ([8d0c431](https://github.com/Langspan/LangSpan.dev/commit/8d0c43196981738d201872795a6e4c161024c1a4)), Refs [#1565](https://github.com/Langspan/LangSpan.dev/issues/1565)
* **tui:** remove the color argument Palette::ink ignored ([ed801d7](https://github.com/Langspan/LangSpan.dev/commit/ed801d7909258298da4f0e14066a813a627f85ac)), Refs [#1774](https://github.com/Langspan/LangSpan.dev/issues/1774)


### Reverts

* [#1786](https://github.com/Langspan/LangSpan.dev/issues/1786) broke main's full suite (replay determinism) ([#1794](https://github.com/Langspan/LangSpan.dev/issues/1794)) ([253d122](https://github.com/Langspan/LangSpan.dev/commit/253d122842db80f35c89f201e992b15cd1faec4f))

## [0.64.0](https://github.com/Langspan/LangSpan.dev/compare/v0.63.0...v0.64.0) (2026-12-18)


### Features

* **tui:** exit with /quit, /exit, Ctrl-D or a second Ctrl-C ([#1682](https://github.com/Langspan/LangSpan.dev/issues/1682)) ([bfe994f](https://github.com/Langspan/LangSpan.dev/commit/bfe994f4328bb82f1aad9a0c841d518009dad051))
* **tui:** place the input directly after the transcript ([cffaf4f](https://github.com/Langspan/LangSpan.dev/commit/cffaf4fa264cca7ebaf3570cf6dcf25af2882e8f)), Refs [#1695](https://github.com/Langspan/LangSpan.dev/issues/1695)
* **tui:** place the input directly after the transcript (re-land with setup guide fix) ([954b03d](https://github.com/Langspan/LangSpan.dev/commit/954b03d8e62a7f22239eeaeb6fd935263ab0d487)), Refs [#1764](https://github.com/Langspan/LangSpan.dev/issues/1764)
* **tui:** preserve shell history and show a welcome card on launch ([daf3d55](https://github.com/Langspan/LangSpan.dev/commit/daf3d551d6399b8626db9f2eec844f6da4823cf5)), Refs [#1691](https://github.com/Langspan/LangSpan.dev/issues/1691)


### Bug fixes

* **bench:** allow the owned function span in same-file trials ([#1679](https://github.com/Langspan/LangSpan.dev/issues/1679)) ([e51543a](https://github.com/Langspan/LangSpan.dev/commit/e51543abaa035553b10ab3643989b04549138dd6))
* **bench:** score committed callers when replay diverges ([#1683](https://github.com/Langspan/LangSpan.dev/issues/1683)) ([c089abd](https://github.com/Langspan/LangSpan.dev/commit/c089abda3b0f55d7205d3fddbfb72934f2f0fcae))
* **ci:** fast lane selects setup and tui_matrix when the launch path changes ([937f3cc](https://github.com/Langspan/LangSpan.dev/commit/937f3cc898f8a139f9fd03f0e38ff3e3ba6079d0)), Refs [#1756](https://github.com/Langspan/LangSpan.dev/issues/1756)
* **ci:** report all-ignored changed test binaries instead of failing the fast lane ([#1769](https://github.com/Langspan/LangSpan.dev/issues/1769)) ([2cbac0a](https://github.com/Langspan/LangSpan.dev/commit/2cbac0acd8dd033f6bb7626da70124844409d11a)), Refs [#1747](https://github.com/Langspan/LangSpan.dev/issues/1747)
* **ci:** run changed test binaries in the fast lane and fail when they run no tests ([#1744](https://github.com/Langspan/LangSpan.dev/issues/1744)) ([d409b5f](https://github.com/Langspan/LangSpan.dev/commit/d409b5f2e606b9f2dd4214168c4f9961dfe248e1))
* **coordinator:** keep held edits during host permission prompts ([#1703](https://github.com/Langspan/LangSpan.dev/issues/1703)) ([151e6bf](https://github.com/Langspan/LangSpan.dev/commit/151e6bfdf9a811dff353e952a9b715822098f713))
* **core:** use the default retry delay for permission-held symbols ([#1710](https://github.com/Langspan/LangSpan.dev/issues/1710)) ([20f56e6](https://github.com/Langspan/LangSpan.dev/commit/20f56e63a729b19364b91c94052a97d85c70b81f))
* **gate-checks:** treat a zero push base as no base ([#1708](https://github.com/Langspan/LangSpan.dev/issues/1708)) ([b645c35](https://github.com/Langspan/LangSpan.dev/commit/b645c354146ff4542128bac6009cd00816a5dd77))
* **hook:** admit tool writes under the session's own lease ([#1697](https://github.com/Langspan/LangSpan.dev/issues/1697)) ([5b6f296](https://github.com/Langspan/LangSpan.dev/commit/5b6f296ac58990f7e3a3e027102f3bd0e731c66f))
* **hooks:** answer PostToolUseFailure with its own event name ([#1729](https://github.com/Langspan/LangSpan.dev/issues/1729)) ([11f7789](https://github.com/Langspan/LangSpan.dev/commit/11f77899ed3287988831c574af1bda1ecd9a1ec4))
* **install:** pin an empty network domain list in the Codex profile ([4630c60](https://github.com/Langspan/LangSpan.dev/commit/4630c60ffa6d33bc01fabb52f5e5bce119d9eb03)), Refs [#1722](https://github.com/Langspan/LangSpan.dev/issues/1722)
* **landing:** count only the onto branch's push run in promotion postsubmit ([#1735](https://github.com/Langspan/LangSpan.dev/issues/1735)) ([e161d5d](https://github.com/Langspan/LangSpan.dev/commit/e161d5d0fb9d9cabf40a82e44b8bcb4eebf639cd))
* **landing:** count reply latency toward the renewal interval ([#1685](https://github.com/Langspan/LangSpan.dev/issues/1685)) ([f59c7b4](https://github.com/Langspan/LangSpan.dev/commit/f59c7b47f3b047195b259964fbfc93aa1a60d7e5))
* **live-terminal:** wait for the status line's current copy while navigating ([b2cbab0](https://github.com/Langspan/LangSpan.dev/commit/b2cbab08d1339ee127b857d71cd7e053c7502e9d)), Refs [#1739](https://github.com/Langspan/LangSpan.dev/issues/1739)
* **setup:** allow the coordinator socket in a read-only Codex profile ([#1700](https://github.com/Langspan/LangSpan.dev/issues/1700)) ([102850b](https://github.com/Langspan/LangSpan.dev/commit/102850bed522391263038434b228f5eb080d9bf4))
* **setup:** clear a resolved Codex trust failure when the plan leaves trust out ([e14562f](https://github.com/Langspan/LangSpan.dev/commit/e14562f9f1dbf0e42ae57b70618c9ee8e87fae92)), Refs [#1745](https://github.com/Langspan/LangSpan.dev/issues/1745)
* **setup:** clear Codex's recorded trust failure when Codex finds no untrusted hooks ([58ef641](https://github.com/Langspan/LangSpan.dev/commit/58ef641c600ecc27fa381b491e674df0cdb0cc4d)), Refs [#1740](https://github.com/Langspan/LangSpan.dev/issues/1740)
* **setup:** explain Codex trust gaps instead of reprompting empty plans ([fa8be6a](https://github.com/Langspan/LangSpan.dev/commit/fa8be6af0ecec39ad2e428a5f1cd167654b676f9)), Refs [#1737](https://github.com/Langspan/LangSpan.dev/issues/1737)
* **setup:** measure kept rows with the rendered cell width ([066d34f](https://github.com/Langspan/LangSpan.dev/commit/066d34ffef96cbb7dce545ab6c1bb9802b93dfda)), Refs [#1772](https://github.com/Langspan/LangSpan.dev/issues/1772)
* **setup:** preserve the client socket path in Codex profiles ([#1723](https://github.com/Langspan/LangSpan.dev/issues/1723)) ([b5b204b](https://github.com/Langspan/LangSpan.dev/commit/b5b204b3547ea9b2f4b9e281199ecd709a0adca8))
* **setup:** protect another state directory's LaunchAgent ([#1689](https://github.com/Langspan/LangSpan.dev/issues/1689)) ([672a966](https://github.com/Langspan/LangSpan.dev/commit/672a96623307d7b490a78f532c7e6990e9b86643))
* **setup:** retry Codex trust once its config or hooks change ([#1741](https://github.com/Langspan/LangSpan.dev/issues/1741)) ([77e089b](https://github.com/Langspan/LangSpan.dev/commit/77e089b1fa3bb62b89639aa0c0816dc126f5ac30))
* **setup:** rewrap kept transcript rows when the terminal gets narrower ([a93c3a0](https://github.com/Langspan/LangSpan.dev/commit/a93c3a0afcae4634226180edfd735f79beb20394)), Refs [#1768](https://github.com/Langspan/LangSpan.dev/issues/1768)
* **setup:** show the Codex hook trust step in the plan before asking ([e0deaca](https://github.com/Langspan/LangSpan.dev/commit/e0deacad506310216f1a46d3e422ed769d977f1e)), Refs [#1736](https://github.com/Langspan/LangSpan.dev/issues/1736)
* **setup:** trust LangSpan's own Codex hooks during setup --yes ([#1730](https://github.com/Langspan/LangSpan.dev/issues/1730)) ([95b18fe](https://github.com/Langspan/LangSpan.dev/commit/95b18fe1603004bb14b03552c6c413b78e2cf736))
* **swarm:** acknowledge the assignment brief --wait returns ([#1718](https://github.com/Langspan/LangSpan.dev/issues/1718)) ([dd891ae](https://github.com/Langspan/LangSpan.dev/commit/dd891ae6b8dfba0e578817f170f1331ed5b96d96))
* **swarm:** keep the brief --wait ack request id within the cap ([#1726](https://github.com/Langspan/LangSpan.dev/issues/1726)) ([c7eb406](https://github.com/Langspan/LangSpan.dev/commit/c7eb406f857e3083e81fec5d0987f1a140a01997))
* **swarm:** keep waiting for an assignment until the worker joins ([#1719](https://github.com/Langspan/LangSpan.dev/issues/1719)) ([a39f4ab](https://github.com/Langspan/LangSpan.dev/commit/a39f4ab9b03ffd2dcc140e73d5dc3d86602d4bf4))
* **swarm:** keep window title updates best-effort ([#1693](https://github.com/Langspan/LangSpan.dev/issues/1693)) ([fc1b2f0](https://github.com/Langspan/LangSpan.dev/commit/fc1b2f0328284debea1411927b3d8c53ad8df19d))
* **swarm:** print the waited assignment before acking it ([#1727](https://github.com/Langspan/LangSpan.dev/issues/1727)) ([3de0c41](https://github.com/Langspan/LangSpan.dev/commit/3de0c410108c83c2a35919614f15c74a4169548b))
* **swarm:** prompt workers only when the swarm starts with a goal ([a40c9b1](https://github.com/Langspan/LangSpan.dev/commit/a40c9b1d29de8753385a9ed5638aade51da7dbe6)), Refs [#1720](https://github.com/Langspan/LangSpan.dev/issues/1720)
* **swarm:** start the lead on the goal and prompt Codex workers ([#1690](https://github.com/Langspan/LangSpan.dev/issues/1690)) ([05c95af](https://github.com/Langspan/LangSpan.dev/commit/05c95af90825b8dc2220c4520f08f52cba21b0a4))
* **swarm:** start workers on assignments from the lead ([#1698](https://github.com/Langspan/LangSpan.dev/issues/1698)) ([2059691](https://github.com/Langspan/LangSpan.dev/commit/20596915bd06600b980779dba66b3d6759136e6a))
* **test:** observe PTY readiness with a stalled coordinator ([c8d7c42](https://github.com/Langspan/LangSpan.dev/commit/c8d7c42ea2de31ce5bdb9a9c190d70bf5685ede1)), Refs [#1770](https://github.com/Langspan/LangSpan.dev/issues/1770)
* **tui:** clear the swarm header held count after release ([#1728](https://github.com/Langspan/LangSpan.dev/issues/1728)) ([dc2da48](https://github.com/Langspan/LangSpan.dev/commit/dc2da488951ec308b2e7d92d1898c83dd6784d19))
* **tui:** count a joined lane that shows the working mark ([2c8d867](https://github.com/Langspan/LangSpan.dev/commit/2c8d867eecfeeff12651076fe63f341bd64db61b)), Refs [#1717](https://github.com/Langspan/LangSpan.dev/issues/1717)
* **tui:** count joined Antigravity members with activity labels ([#1715](https://github.com/Langspan/LangSpan.dev/issues/1715)) ([00ee957](https://github.com/Langspan/LangSpan.dev/commit/00ee957b0bb8cd825198df73a8a1bf4b38bf8f1a))
* **tui:** count working swarm members from their displayed state ([#1692](https://github.com/Langspan/LangSpan.dev/issues/1692)) ([f731bc3](https://github.com/Langspan/LangSpan.dev/commit/f731bc390c297afc92d95b5bcd12e43e97f0721a))
* **tui:** Ctrl-D with a draft never inserts text ([#1731](https://github.com/Langspan/LangSpan.dev/issues/1731)) ([42c093f](https://github.com/Langspan/LangSpan.dev/commit/42c093fff1bad8ddb22825873640eb9a6e460641))
* **tui:** keep the input placeholder readable at narrow widths ([701771f](https://github.com/Langspan/LangSpan.dev/commit/701771fe49c2d4b583a6a58f6831ae0af2d35db0)), Refs [#1699](https://github.com/Langspan/LangSpan.dev/issues/1699)
* **tui:** keep the prompt draft unchanged on Ctrl-D and other Ctrl keys ([#1716](https://github.com/Langspan/LangSpan.dev/issues/1716)) ([f71d80e](https://github.com/Langspan/LangSpan.dev/commit/f71d80e23e2cec2d799e0fe9b910abf24f8ed0f1))
* **tui:** match the brand accent to the terminal color depth ([04f0407](https://github.com/Langspan/LangSpan.dev/commit/04f04072add8d8500c821415ed4174c35e879f48)), Refs [#1757](https://github.com/Langspan/LangSpan.dev/issues/1757)
* **tui:** name only supported hosts in setup and help ([#1681](https://github.com/Langspan/LangSpan.dev/issues/1681)) ([9f4de73](https://github.com/Langspan/LangSpan.dev/commit/9f4de7389f9e2731651f01b07fdae3077a496f18))
* **tui:** name the real exits in the shortcuts help ([#1714](https://github.com/Langspan/LangSpan.dev/issues/1714)) ([891b857](https://github.com/Langspan/LangSpan.dev/commit/891b8574b043e49f5958cd72e3015e05aa716f7c))
* **tui:** open setup without folder name when cwd is unavailable ([98e360f](https://github.com/Langspan/LangSpan.dev/commit/98e360f50a9a111c14b885170712f8bf1de06c87)), Refs [#1755](https://github.com/Langspan/LangSpan.dev/issues/1755)


### Reverts

* feat(tui): place the input directly after the transcript (main red) ([90938cf](https://github.com/Langspan/LangSpan.dev/commit/90938cf66dbb37d1c93c62d152e01b51902756c0))
* test(ci): [fire-drill] intentional red main 20261217-114929 (main red) ([81b8ce1](https://github.com/Langspan/LangSpan.dev/commit/81b8ce131a5cc90946af306fc8104dc59fa46af5))
* test(ci): [fire-drill] intentional red main 20261217-134251 (main red) ([a87d318](https://github.com/Langspan/LangSpan.dev/commit/a87d318411351a161c81eeb3ad4a2a1df3d140e3))

## [0.63.0](https://github.com/Langspan/LangSpan.dev/compare/v0.62.0...v0.63.0) (2026-12-16)


### Features

* **admission:** resume semantic conflicts through holder polling ([#1573](https://github.com/Langspan/LangSpan.dev/issues/1573)) ([83effea](https://github.com/Langspan/LangSpan.dev/commit/83effea57abe32629a2978115ac1b0226f3d9c8b))
* **cli:** expose headless swarms and worker registration ([#1663](https://github.com/Langspan/LangSpan.dev/issues/1663)) ([cc7dfff](https://github.com/Langspan/LangSpan.dev/commit/cc7dfff5a9e838fcc822c3fd884c260cd4e4e258))
* **cli:** open the terminal workspace with live ([#1574](https://github.com/Langspan/LangSpan.dev/issues/1574)) ([9296a19](https://github.com/Langspan/LangSpan.dev/commit/9296a19d0801eed440397e85d1008d7c316a4a0b))
* **cli:** run a check against only this session's lines ([#1532](https://github.com/Langspan/LangSpan.dev/issues/1532)) ([0547357](https://github.com/Langspan/LangSpan.dev/commit/05473577fa4a89c63834b3d8f46ad24f652e9910))
* **core:** semantic_conflict outcome, new vector files and MCP -32005 ([#1569](https://github.com/Langspan/LangSpan.dev/issues/1569)) ([c3fde69](https://github.com/Langspan/LangSpan.dev/commit/c3fde69839cbb52500a9e846441a82c7c63acca4))
* **mcp:** offer a compact WCP tool list and skill ([#1607](https://github.com/Langspan/LangSpan.dev/issues/1607)) ([0bb6a73](https://github.com/Langspan/LangSpan.dev/commit/0bb6a732b2161a253761656132e32ffab33523ee))
* **retention:** rotate gate checkouts and enforce build disk limits ([#1584](https://github.com/Langspan/LangSpan.dev/issues/1584)) ([67601cf](https://github.com/Langspan/LangSpan.dev/commit/67601cf4847cb4f3f90ce00e7d00a6c4b0dab497))
* **semantic:** connect registration-scoped graph facts to daemon admission ([#1572](https://github.com/Langspan/LangSpan.dev/issues/1572)) ([e36d771](https://github.com/Langspan/LangSpan.dev/commit/e36d771b826e66cc7a7eee593fe296f4e9ab52bd))
* **semantic:** enable blocking by default in the daemon ([#1619](https://github.com/Langspan/LangSpan.dev/issues/1619)) ([4b4d18e](https://github.com/Langspan/LangSpan.dev/commit/4b4d18e6f7b2f0be4a8254ede8d30d9c5c96acd8))
* **semantic:** turn semantic blocking on with the Map breaking-change beat ([#1586](https://github.com/Langspan/LangSpan.dev/issues/1586)) ([973f2d3](https://github.com/Langspan/LangSpan.dev/commit/973f2d38c185e82f4189d1e612cd3cea4f700da4))
* **setup:** install the LangSpan status line in Grok Build ([#1642](https://github.com/Langspan/LangSpan.dev/issues/1642)) ([8558beb](https://github.com/Langspan/LangSpan.dev/commit/8558beb3da3e877cea38a068ffe16a4516854ce6))
* **swarm:** let headless sessions share the task ledger ([#1526](https://github.com/Langspan/LangSpan.dev/issues/1526)) ([7f72bbe](https://github.com/Langspan/LangSpan.dev/commit/7f72bbe45a46ffc070ebebedb91834e98c00142b))
* **tui:** feed live semantic refusals into the Map ([#1595](https://github.com/Langspan/LangSpan.dev/issues/1595)) ([bc0db23](https://github.com/Langspan/LangSpan.dev/commit/bc0db2370fbe0fee35862229f4f124c83a174862))
* **tui:** record the scripted story for the README hero ([#1621](https://github.com/Langspan/LangSpan.dev/issues/1621)) ([4670fdd](https://github.com/Langspan/LangSpan.dev/commit/4670fdd9e92b91d18e6a03cc9011341c531be0bb))
* **tui:** show the breaking-change beat on Map in the scripted story ([#1609](https://github.com/Langspan/LangSpan.dev/issues/1609)) ([be19f5a](https://github.com/Langspan/LangSpan.dev/commit/be19f5a29e855487a9dd23d2196b7caf36fff5ab))
* **tui:** wire the Option E front door to the existing backend ([#1653](https://github.com/Langspan/LangSpan.dev/issues/1653)) ([f95d8f4](https://github.com/Langspan/LangSpan.dev/commit/f95d8f4c68fdae5a0499570ded4c153957aba37e))
* **wcp:** dispatch v0.1 operation namespaces ([#1602](https://github.com/Langspan/LangSpan.dev/issues/1602)) ([32de079](https://github.com/Langspan/LangSpan.dev/commit/32de079c7b302bb1f7fb801b74a4c8bcbfa91b43))
* **wcp:** negotiate coordinator capabilities over IPC and stdio ([#1598](https://github.com/Langspan/LangSpan.dev/issues/1598)) ([b4e1e41](https://github.com/Langspan/LangSpan.dev/commit/b4e1e41c5d0005752915cd087a47b98ef3a39d7d))
* **wcp:** publish the v0.1 discovery contract and bindings ([#1605](https://github.com/Langspan/LangSpan.dev/issues/1605)) ([1227e73](https://github.com/Langspan/LangSpan.dev/commit/1227e736f001470a530fce2ebea49c700195001f))


### Bug fixes

* **bench:** apply a stand-in Edit to the file as it is when admitted ([#1647](https://github.com/Langspan/LangSpan.dev/issues/1647)) ([b7fe576](https://github.com/Langspan/LangSpan.dev/commit/b7fe57682e4e830b1a52c711804d33cdc5d25385))
* **ci:** let the fast-lane checks read the widened TUI filter ([#1668](https://github.com/Langspan/LangSpan.dev/issues/1668)) ([1bb8d2c](https://github.com/Langspan/LangSpan.dev/commit/1bb8d2c81e6dd4959c2d7e33f78a73c0819e7cf0))
* **core:** count prevented conflicts once per holder episode ([#1639](https://github.com/Langspan/LangSpan.dev/issues/1639)) ([98c723e](https://github.com/Langspan/LangSpan.dev/commit/98c723ebc3d9e837ccdd6377052062a54ab61353))
* **core:** count sessions refused by a live holder as waiting ([#1630](https://github.com/Langspan/LangSpan.dev/issues/1630)) ([bbcb85b](https://github.com/Langspan/LangSpan.dev/commit/bbcb85b25b721a00282dc78885a8cf141411821f))
* **core:** end hooked sessions when their witnessed host exits ([#1626](https://github.com/Langspan/LangSpan.dev/issues/1626)) ([76d76b0](https://github.com/Langspan/LangSpan.dev/commit/76d76b0e2e428b169daf6d9ed7fe86e910254b86))
* **hook:** admit a released disjoint edit instead of refusing it as stale ([#1669](https://github.com/Langspan/LangSpan.dev/issues/1669)) ([65c6853](https://github.com/Langspan/LangSpan.dev/commit/65c68538fe9dd9945ccb91faf3c2cc85fc7c7ef5))
* **hook:** admit writes to unread files that nobody else changed ([#1641](https://github.com/Langspan/LangSpan.dev/issues/1641)) ([1c73790](https://github.com/Langspan/LangSpan.dev/commit/1c73790f78ee02eb33ef097be1b1919b5832d265))
* **hook:** serialize in-flight writes to one file ([#1662](https://github.com/Langspan/LangSpan.dev/issues/1662)) ([bf8ca5b](https://github.com/Langspan/LangSpan.dev/commit/bf8ca5be94f0a1977191cbc7c6fe273a3b1dbc2c))
* **land:** size the state disk floor to the volume ([#1660](https://github.com/Langspan/LangSpan.dev/issues/1660)) ([412b4e6](https://github.com/Langspan/LangSpan.dev/commit/412b4e68028ecf74aa2109ff891e7d67b553ce9e))
* **ownership:** credit disjoint overlapping edits to their writers ([#1656](https://github.com/Langspan/LangSpan.dev/issues/1656)) ([1590831](https://github.com/Langspan/LangSpan.dev/commit/15908314f0db50a4a595fecb11c36322ba707e57))
* **setup:** cover the WCP skill in the verbose plan test ([#1612](https://github.com/Langspan/LangSpan.dev/issues/1612)) ([68c14d2](https://github.com/Langspan/LangSpan.dev/commit/68c14d2af40fec616d1f86f144718bec8e92bfcf)), Refs [#1611](https://github.com/Langspan/LangSpan.dev/issues/1611)
* **statusline:** say not running only when the coordinator does not answer ([#1674](https://github.com/Langspan/LangSpan.dev/issues/1674)) ([69d0db1](https://github.com/Langspan/LangSpan.dev/commit/69d0db1e4a03616916288c9242c44c8a3b1b943b))
* **tui:** make n launch a swarm from detected hosts ([#1634](https://github.com/Langspan/LangSpan.dev/issues/1634)) ([8982f74](https://github.com/Langspan/LangSpan.dev/commit/8982f742e5e91fa4f35d3bd4752a233ed4bc26a4))
* **tui:** pin the inline prompt and status to the bottom ([#1676](https://github.com/Langspan/LangSpan.dev/issues/1676)) ([94e9072](https://github.com/Langspan/LangSpan.dev/commit/94e9072285c699473108efd2d43cef3372c04d4c))
* **tui:** run Connect's install inside the TUI ([#1633](https://github.com/Langspan/LangSpan.dev/issues/1633)) ([2a866f1](https://github.com/Langspan/LangSpan.dev/commit/2a866f160501e1efd8e0c2caf9d5c6ee376bef68))
* **tui:** show checks ✓ only after a passing check and plain wording when paused ([#1632](https://github.com/Langspan/LangSpan.dev/issues/1632)) ([9e1bafd](https://github.com/Langspan/LangSpan.dev/commit/9e1bafd7d1f8a91f7b95311ad6166fbc1ad992e2))
* **tui:** show the events people need, names not ids, a human /why ([#1667](https://github.com/Langspan/LangSpan.dev/issues/1667)) ([1919eb1](https://github.com/Langspan/LangSpan.dev/commit/1919eb1130bd5432687051b9b11c9dd65c98a67d))
* **wcp:** read the idle socket's timeout frame whole before EOF ([#1678](https://github.com/Langspan/LangSpan.dev/issues/1678)) ([752c0b1](https://github.com/Langspan/LangSpan.dev/commit/752c0b190337876528cfab27ace43163f6f75634))

## [0.62.0](https://github.com/Langspan/LangSpan.dev/compare/v0.61.0...v0.62.0) (2026-12-15)


### Features

* **cli:** open the new TUI from bare langspan ([41e6014](https://github.com/Langspan/LangSpan.dev/commit/41e6014811d18c27280e846b676b19b227d7d2ec))
* **core:** hold precise direct dependents of leased public symbols ([c8bac13](https://github.com/Langspan/LangSpan.dev/commit/c8bac13f9d3cb3d81affdfb18a845e6628ec8d0e))
* **graph:** hydrate workspace direct uses from SQLite ([c83496d](https://github.com/Langspan/LangSpan.dev/commit/c83496d5df0797e5774d386827c1f349598c2eaf))
* **graph:** index direct semantic uses per workspace ([1677317](https://github.com/Langspan/LangSpan.dev/commit/16773172d01ec0eca7576796ab342716581971bc))
* **graph:** prune subgraphs on unregister and worktree removal ([c86bf9c](https://github.com/Langspan/LangSpan.dev/commit/c86bf9cae5e9abbe9a3b725f9c8cb58f6834dad7))
* **graph:** refresh semantic facts for changed file versions ([f3007de](https://github.com/Langspan/LangSpan.dev/commit/f3007de95d3a6fe23ed2fefc2a052eb11a6453bb))
* **ship:** open or update pull request with --pr ([63430a8](https://github.com/Langspan/LangSpan.dev/commit/63430a8a1fe10ad3e9a3fb5a908ba21eea0e3c84))
* **swarm:** offer Grok Build as a swarm lead or member ([485f774](https://github.com/Langspan/LangSpan.dev/commit/485f7740eaf773049ad13cf2e131cec0084f2cf6))
* **tui:** add core model, fixtures, motion, and TestBackend harness ([a3cc820](https://github.com/Langspan/LangSpan.dev/commit/a3cc8204fed306cb2c7dcabe49d2c722c4224439))
* **tui:** draw the Map ego-graph and the Enter drawer ([f780a4f](https://github.com/Langspan/LangSpan.dev/commit/f780a4f414e9ab6d4248ea47c47436773bcb9e11))
* **tui:** one-screen first-run onboarding and the n new swarm dialog ([7e7ece3](https://github.com/Langspan/LangSpan.dev/commit/7e7ece3d52e7682fd3f45d69e9a82dc67cae1a7f))
* **tui:** open the workspace from bare langspan ([cf9d136](https://github.com/Langspan/LangSpan.dev/commit/cf9d136e12beb7029f926fbef5e2b7a022402f20))
* **tui:** record the 15-second swarm demo and test keys and resizes ([3b35577](https://github.com/Langspan/LangSpan.dev/commit/3b3557730b435f86d1a12ed0c2ff8b102d3104a8))
* **tui:** shell, honest header and Progress tab ([812b030](https://github.com/Langspan/LangSpan.dev/commit/812b03009e93825136e636ce98a28f5dc123b85d))
* **tui:** wire first-run onboarding and n new swarm into App ([75f83ac](https://github.com/Langspan/LangSpan.dev/commit/75f83aca5fb9556d9b7e4b8f66cec803e78b55bd))
* **tui:** wire first-run onboarding and n new swarm into App ([b5e110a](https://github.com/Langspan/LangSpan.dev/commit/b5e110a6881a91bca5d4a4a9d8273229fefb8359))
* **tui:** wire the Map and Enter drawer into the shell ([abdf674](https://github.com/Langspan/LangSpan.dev/commit/abdf674a069f9065fe5bb9cd81ceaae60974356e))


### Bug fixes

* **core:** rebind keeps task claim history, proven by a task-ledger stateright model ([e6f90c3](https://github.com/Langspan/LangSpan.dev/commit/e6f90c3a410037344e42d3801cb54cf655cc49c6))
* **dashboard:** correct the guides and restore the landing test deadline allowance ([a0c685a](https://github.com/Langspan/LangSpan.dev/commit/a0c685a34f9bf82156329cc15ac97ce2eb5583f8))
* **docs:** check headless claims with isolated tests ([2c5442b](https://github.com/Langspan/LangSpan.dev/commit/2c5442b1f8c764d6be5c264b479e68b8446f8c14))
* **graph:** discard ambiguous Rust module fallbacks ([9cbe410](https://github.com/Langspan/LangSpan.dev/commit/9cbe41039c9b7ded39a07fdc89711ece1189e66d))
* **setup:** finish retiring the browser dashboard so main is green ([24b8ca4](https://github.com/Langspan/LangSpan.dev/commit/24b8ca4229b286e257f9188de2a358abe4bbfd9e)), Refs [#1577](https://github.com/Langspan/LangSpan.dev/issues/1577), Refs [#1578](https://github.com/Langspan/LangSpan.dev/issues/1578)
* **tui:** address round-1 review findings and ratchets ([7d07298](https://github.com/Langspan/LangSpan.dev/commit/7d07298358289be67b6e678dcc7269fdc8fde858))
* **tui:** bound workspace refresh during navigation ([8fe1575](https://github.com/Langspan/LangSpan.dev/commit/8fe157554117156e8c01bc49643c24cdba5d304a))
* **tui:** match setup hook defaults and truncate onboarding errors ([827b43a](https://github.com/Langspan/LangSpan.dev/commit/827b43a09e290328976c3dabd22bc11e94b168cc))
* **tui:** populate live workers, honor grok-only setup and align thresholds ([2b71a80](https://github.com/Langspan/LangSpan.dev/commit/2b71a80f09000709c694debc1deac5fbdbff65fb))
* **tui:** read workspace state and honor setup checkboxes ([cdd2cbe](https://github.com/Langspan/LangSpan.dev/commit/cdd2cbeede1578422e5d46c3504cdd7201312b41))
* **tui:** render literal footer hints for each drawer state ([8b02915](https://github.com/Langspan/LangSpan.dev/commit/8b029151bf8429651313255955e91881847e4524))
* **tui:** resolve project-hook workspace for real swarm launch ([e65679e](https://github.com/Langspan/LangSpan.dev/commit/e65679e6a2f4142c1c06d6222d3507aa795b73bb))

## [0.61.0](https://github.com/Langspan/LangSpan.dev/compare/v0.60.0...v0.61.0) (2026-12-14)


### Features

* alias claim to exclusive admission ([9518e90](https://github.com/Langspan/LangSpan.dev/commit/9518e90719ca0337f73eb7e9d15eb5fbab07d6cf))
* canonical state summary, watch --ndjson, and the plain-English status line ([a9028af](https://github.com/Langspan/LangSpan.dev/commit/a9028afdeba73cbf49be0931393e5ff49fe0dcf2))
* **cli:** WCP verbs session, claim, release, gate status ([059da4f](https://github.com/Langspan/LangSpan.dev/commit/059da4f7efce8d7cece4d0ac1f3e7008f546b2b3))
* derive the state summary from local sessions and placed events ([59b5df4](https://github.com/Langspan/LangSpan.dev/commit/59b5df4b6e180fb294588e7c26affe6d229cd91a))
* describe the JSON summary in command help ([94b9449](https://github.com/Langspan/LangSpan.dev/commit/94b94498580ed9d3328220e01fc6561260d1dca7))
* document headless status and the state event stream ([5fad62e](https://github.com/Langspan/LangSpan.dev/commit/5fad62eadf72c3d7776f0ff5c2b9d670f294e645))
* exit watch when its output pipe closes between events ([56cd45a](https://github.com/Langspan/LangSpan.dev/commit/56cd45aaa41dbf51f3abe526d85914fa970d236b))
* **gate-checks:** a literal update may shorten an expectation only as an exact assert_eq argument ([e903c9d](https://github.com/Langspan/LangSpan.dev/commit/e903c9d78418cbe04c70bd3351b15bdb5c5c9a76))
* **gate-checks:** clear expectation literal updates that track rewritten production strings ([067b60d](https://github.com/Langspan/LangSpan.dev/commit/067b60deb47ce828172d1f3a0e8ec8a674f8b3fe))
* **gate-checks:** clear golden updates and tests deleted with their code in test-integrity diff ([418ec73](https://github.com/Langspan/LangSpan.dev/commit/418ec73a632e8a7d29f25d0c7075f6e1492b563c))
* **gate-checks:** deterministic test-integrity fast path for golden updates and tests deleted with their code ([2425150](https://github.com/Langspan/LangSpan.dev/commit/24251507f07450283d31555f6db87ccdbe73372b))
* **gate-checks:** deterministic test-integrity rule for expectation literal updates ([7d9c509](https://github.com/Langspan/LangSpan.dev/commit/7d9c509a2524732898ebe54517f243e877f36ccf))
* **gate-checks:** partial fragments drop only punctuation; clear expected objects extended with production keys ([f5c0bdd](https://github.com/Langspan/LangSpan.dev/commit/f5c0bdd8ae5a0346fad797bcb82355d182f596e5))
* **install:** native Grok hooks, a stall-proof watcher guard and a compat-import warning ([#1374](https://github.com/Langspan/LangSpan.dev/issues/1374)) ([38226fc](https://github.com/Langspan/LangSpan.dev/commit/38226fc30f3f90d4dc44712b967158eac9ff55e4))
* keep headless output independent of status line rendering ([da66899](https://github.com/Langspan/LangSpan.dev/commit/da668992d244aed49939ee75c2c9387a8f05ac8d))
* **land:** close issues after the landed commit passes main CI ([e30c1ba](https://github.com/Langspan/LangSpan.dev/commit/e30c1ba85b1fc503907bb5f5ec0aece6ec621d4b))
* match state summary types to the negotiated Rust frames ([a7d5291](https://github.com/Langspan/LangSpan.dev/commit/a7d52911eb339bdf76208ab7e711491959b9c409))
* negotiate the summary command vector and verify timely watch exit ([373e14c](https://github.com/Langspan/LangSpan.dev/commit/373e14cf62bb8710e1a8c9184d0b9c68e19cea44))
* publish state summary in capability fixtures and the core API list ([2bd7a07](https://github.com/Langspan/LangSpan.dev/commit/2bd7a073d53d071bf1c2b78261b694d4c53f16bf))
* read recorded gate receipts for a commit tree ([147e1ae](https://github.com/Langspan/LangSpan.dev/commit/147e1aebb9c4717ffa40e7c079ac4bf8ba0047c5))
* record the public core and CLI interfaces for state summaries ([18daa67](https://github.com/Langspan/LangSpan.dev/commit/18daa676b67171f055e37241650ff08d70652b23))
* release live leases by covered path ([479e8e8](https://github.com/Langspan/LangSpan.dev/commit/479e8e8ffe1055f6280323bc3c448fe654665b67))
* resolve gate workspace from the requested directory ([17486b0](https://github.com/Langspan/LangSpan.dev/commit/17486b062977732449239e9034ee1b0f94d66aea))
* resolve watch roots at the caller and flush through the CLI writer ([57267b6](https://github.com/Langspan/LangSpan.dev/commit/57267b6f0b6ff6fdbd165b61536aa3ffd4a347ed))
* serve state summaries through a named protocol capability ([094dcb0](https://github.com/Langspan/LangSpan.dev/commit/094dcb05b135214693a87e67eaaa56a54bbc976a))
* show sessions and their live leases ([ab33a4c](https://github.com/Langspan/LangSpan.dev/commit/ab33a4c9e87250a0d4df717fa4e0394135652438))
* show working sessions and human waits within the status line deadline ([b5b876f](https://github.com/Langspan/LangSpan.dev/commit/b5b876f2d791a4435fc1cf32c2000ea28246280c))
* stream persisted events and expose headless state summaries ([1ba43b9](https://github.com/Langspan/LangSpan.dev/commit/1ba43b9190fa9a081f7aedddb624efdd11db6085))


### Bug fixes

* **doctor:** detect stale and missing Codex hook trust ([d2f6772](https://github.com/Langspan/LangSpan.dev/commit/d2f6772286bc086fdd887bd8f33cdb70b741db25))
* **doctor:** detect stale and missing Codex hook trust ([206954b](https://github.com/Langspan/LangSpan.dev/commit/206954ba1d35b5b2dbdfaa8b90fe9730926908df))
* **doctor:** identify the checkout for Codex hook review ([8b17fc1](https://github.com/Langspan/LangSpan.dev/commit/8b17fc188730fe96314cb764f8afb4fbe1bafe3a))
* **gate-checks:** tool_count_in_docs reads the old UI only if present, and src/tui ([6d0eff7](https://github.com/Langspan/LangSpan.dev/commit/6d0eff7d9ddd48d9901c2969999047f6040c2992))
* **gate-checks:** tool_count_in_docs reads whichever terminal UI exists ([a72f9ce](https://github.com/Langspan/LangSpan.dev/commit/a72f9cee960d9656e902cc3d141447a4797f1532))
* **gates:** actionable comment/TSV diagnostics and shared nextest reader ([ff10de7](https://github.com/Langspan/LangSpan.dev/commit/ff10de74920589cdce702f6860a7665de2f5d051))
* **gates:** cover standalone tool workspaces in Tier 1 ([0bd8869](https://github.com/Langspan/LangSpan.dev/commit/0bd88691b7762437586b5be86cf6191fb3a7578e))
* **gates:** cover standalone tool workspaces in Tier 1 ([290b12e](https://github.com/Langspan/LangSpan.dev/commit/290b12e59272af88abb8ba22469b61707edad4bb))
* **gates:** finish remaining diagnostics and nextest reader hunks ([505dcb0](https://github.com/Langspan/LangSpan.dev/commit/505dcb0bb922c05fbbd79e06d1f934288a338f5a))
* **gates:** handle CRLF nextest comments, shallow checkout fetch, explicit base, and TSV row boundaries ([86fd805](https://github.com/Langspan/LangSpan.dev/commit/86fd80557cd81e402ca0326e7f2518b5b540efa8))
* **graph:** add a Rust public flag for bare pub; nested/private TS and Python definitions are not exported ([513796d](https://github.com/Langspan/LangSpan.dev/commit/513796dbe3b5f114df14a315a4287b7ea58bc36c))
* **graph:** keep Rust exported as any visibility; add a public flag for bare pub ([ef69c13](https://github.com/Langspan/LangSpan.dev/commit/ef69c130a874aafb0aff4c40f47f8006661689fd))
* **graph:** only bare pub is exported in Rust; nested and private TS/Python definitions are not ([c99ce1e](https://github.com/Langspan/LangSpan.dev/commit/c99ce1eb139a196bd2114548549d968aa97ca447))
* **hosts:** give each vendor its own host row without panics ([c58dc13](https://github.com/Langspan/LangSpan.dev/commit/c58dc13b79759d35496b00aaa91f3c22a91f9ed5))
* **hosts:** the dashboard's host names come from the host table ([c3660f1](https://github.com/Langspan/LangSpan.dev/commit/c3660f1e326445cd568284d40af1b57ee4997cf8))
* **land:** resolve the issue repository in the landing gate ([9ffb249](https://github.com/Langspan/LangSpan.dev/commit/9ffb249fbe89ab885f3505150fea31700241de31))
* **live:** retain the home tagline and its narrow-screen coverage ([403d1bf](https://github.com/Langspan/LangSpan.dev/commit/403d1bfe76faa99d0e54ce39a47de59be8d480c6))
* **live:** shimmer the waiting line so animation still emits colour ([13a20cd](https://github.com/Langspan/LangSpan.dev/commit/13a20cd2915166ef688da19e793cb0e9a6787d92))
* **live:** shimmer the waiting line so animation still emits colour ([6de1c18](https://github.com/Langspan/LangSpan.dev/commit/6de1c185fec79394dd487e3f52d70c8439e1b862)), Refs [#1555](https://github.com/Langspan/LangSpan.dev/issues/1555), Refs [#1556](https://github.com/Langspan/LangSpan.dev/issues/1556)
* meet the README budget and clear the Clippy warning ([9d9f26b](https://github.com/Langspan/LangSpan.dev/commit/9d9f26b56a75dc4e6590cea71cb39730aa6853e2))
* **shell:** collect the heredoc prefix without indexed slicing ([4ab3c4a](https://github.com/Langspan/LangSpan.dev/commit/4ab3c4a4d3a9e8b5fde76024b2cbc07b8634a2a3)), Refs [#1472](https://github.com/Langspan/LangSpan.dev/issues/1472)
* **shell:** distinguish printed push mentions from executable commands ([60c30d0](https://github.com/Langspan/LangSpan.dev/commit/60c30d00ff60ee89700bb7ab2ff7780a6156c3ca)), Refs [#1472](https://github.com/Langspan/LangSpan.dev/issues/1472)
* **shell:** distinguish push mentions from executable commands ([4d1c91c](https://github.com/Langspan/LangSpan.dev/commit/4d1c91c01c5547c1c798e9c613999c7154bc98c1))

## [0.60.0](https://github.com/Langspan/LangSpan.dev/compare/v0.59.2...v0.60.0) (2026-12-13)


### Features

* **gate-checks:** allowlist the langspan-reviewer app (id 368378232) ([2ebdde4](https://github.com/Langspan/LangSpan.dev/commit/2ebdde493f7dcd277b392a4a0e3f559161cb18ec))
* **gate-checks:** let an allowlisted reviewer app clear golden-only findings ([0622a28](https://github.com/Langspan/LangSpan.dev/commit/0622a283dd67162dea8d0f14f1821b90c66dcd39))
* **gate-checks:** refuse a test time limit nextest never lets run out ([#1480](https://github.com/Langspan/LangSpan.dev/issues/1480)) ([6b0e366](https://github.com/Langspan/LangSpan.dev/commit/6b0e3662ceb5b9f95d53f9b1b7a427cd154b06aa))


### Bug fixes

* **briefing:** swarm brief prints --request-id on mutation commands ([#1424](https://github.com/Langspan/LangSpan.dev/issues/1424)) ([3091a7f](https://github.com/Langspan/LangSpan.dev/commit/3091a7f241a9e03b30a8aab7eca03649b02bd9b0))
* **gate-checks:** bind reviewer-app approval to the head and keep golden deletions human ([829ff2d](https://github.com/Langspan/LangSpan.dev/commit/829ff2df7741674d9bca2a88ed1a9920aa90cc81))
* **gate-checks:** name the golden rename rule instead of commenting it ([164d400](https://github.com/Langspan/LangSpan.dev/commit/164d400a835c7cd076c02f5469e0f8f1954dc9f6))
* **gate-checks:** test-budgets fails closed on what it can't read, scoped to what sets a kill time ([#1480](https://github.com/Langspan/LangSpan.dev/issues/1480)) ([69faf0f](https://github.com/Langspan/LangSpan.dev/commit/69faf0f2a97a5d91d04fd8bb94e25f929109b51a))
* **gate-checks:** test-budgets reads nextest's config and test names as nextest does ([#1480](https://github.com/Langspan/LangSpan.dev/issues/1480)) ([14ada93](https://github.com/Langspan/LangSpan.dev/commit/14ada936d5c1ba9ddc4d83d53c5b808f53fba9ea))
* **gate:** name the workspace-wide inputs instead of commenting them ([#1452](https://github.com/Langspan/LangSpan.dev/issues/1452)) ([5c1c7fa](https://github.com/Langspan/LangSpan.dev/commit/5c1c7fa19587bb84616573cb869591fd456f19bd))
* **gate:** Tier 1 clippy lints the workspace for shared inputs ([#1452](https://github.com/Langspan/LangSpan.dev/issues/1452)) ([d07f3e0](https://github.com/Langspan/LangSpan.dev/commit/d07f3e0e22e43328696dc9a9cee3201f97f3e74d))
* **recap:** measure the away gap on the anchored clock ([#1418](https://github.com/Langspan/LangSpan.dev/issues/1418)) ([821378a](https://github.com/Langspan/LangSpan.dev/commit/821378a58b6526fe81f848df39f5b7e4b0d0409f))
* **recap:** measure the away gap on the anchored clock ([#1423](https://github.com/Langspan/LangSpan.dev/issues/1423)) ([a8f70fa](https://github.com/Langspan/LangSpan.dev/commit/a8f70fa753ef3b60a0bfe79cda967a114ab93021))
* **release-smoke:** measure the replay ceiling against an injectable clock ([#1500](https://github.com/Langspan/LangSpan.dev/issues/1500)) ([1f151ce](https://github.com/Langspan/LangSpan.dev/commit/1f151ce3dad206232e6cca7753d978f918548c7a))
* **remote:** drop baselines and in-flight results when the link was turned on again ([#1486](https://github.com/Langspan/LangSpan.dev/issues/1486)) ([b8820a5](https://github.com/Langspan/LangSpan.dev/commit/b8820a5e2bdc9fd8d4984db4d88f7249a0ded42d))
* **remote:** end a pass on a refused forget without counting it as a recovery ([#1486](https://github.com/Langspan/LangSpan.dev/issues/1486)) ([1096637](https://github.com/Langspan/LangSpan.dev/commit/10966371533cc1619e180f8d86ff45eb4a4d679c))
* **tests:** each test's own time limit fits the time nextest gives it ([#1480](https://github.com/Langspan/LangSpan.dev/issues/1480), [#1476](https://github.com/Langspan/LangSpan.dev/issues/1476)) ([fb5a65e](https://github.com/Langspan/LangSpan.dev/commit/fb5a65e2a88b9e23623f19901f576f2c2b4b85ea)), Fixes [#1476](https://github.com/Langspan/LangSpan.dev/issues/1476)
* **upgrade:** measure the replay ceiling against an injectable clock ([#1500](https://github.com/Langspan/LangSpan.dev/issues/1500)) ([7c8a8e8](https://github.com/Langspan/LangSpan.dev/commit/7c8a8e86ccfd4becfee7d796881cefe987b6ad0f))

## [0.59.2](https://github.com/Langspan/LangSpan.dev/compare/v0.59.1...v0.59.2) (2026-12-12)


### Bug fixes

* **fuzz:** the test_output target imports the module where it now lives ([#1479](https://github.com/Langspan/LangSpan.dev/issues/1479)) ([ac92cef](https://github.com/Langspan/LangSpan.dev/commit/ac92cef9d6d0dd8b043b517da78eb8a2728fa7c5))
* **fuzz:** the test_output target imports the module where it now lives ([#1479](https://github.com/Langspan/LangSpan.dev/issues/1479)) ([09b3d7a](https://github.com/Langspan/LangSpan.dev/commit/09b3d7af13a9014f2de9721fbb1ff19372260b87))

## [0.59.1](https://github.com/Langspan/LangSpan.dev/compare/v0.59.0...v0.59.1) (2026-12-12)


### Bug fixes

* **gate-checks:** give tests that expect a finished parse a 60 s deadline ([#1471](https://github.com/Langspan/LangSpan.dev/issues/1471)) ([75c406f](https://github.com/Langspan/LangSpan.dev/commit/75c406fb0103239637b656c705aea543e1698cfc)), Fixes [#1471](https://github.com/Langspan/LangSpan.dev/issues/1471)
* **gate-checks:** test deadlines a loaded runner cannot run out ([#1471](https://github.com/Langspan/LangSpan.dev/issues/1471)) ([8cc4c3a](https://github.com/Langspan/LangSpan.dev/commit/8cc4c3a87ad16e1a0df98e73c22c2d43fb04a38a))
* **hook:** end a finished worker whose SubagentStop was dropped ([#1465](https://github.com/Langspan/LangSpan.dev/issues/1465)) ([33cc12a](https://github.com/Langspan/LangSpan.dev/commit/33cc12a690fa0c85f6daaf7ee4b5fd3a8935eeb2))
* **hook:** end a finished worker whose SubagentStop was dropped ([#1465](https://github.com/Langspan/LangSpan.dev/issues/1465)) ([595b36f](https://github.com/Langspan/LangSpan.dev/commit/595b36f80e853a70401a58e09963773c3f9243b6)), Fixes [#1465](https://github.com/Langspan/LangSpan.dev/issues/1465)

## [0.59.0](https://github.com/Langspan/LangSpan.dev/compare/v0.58.0...v0.59.0) (2026-12-12)


### Features

* **release-smoke:** enforce the perf ceilings at about 3x the slowest CI median ([#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)) ([d6b154d](https://github.com/Langspan/LangSpan.dev/commit/d6b154d74c1ec513f0658f2dd05dd201f3fa7716))


### Bug fixes

* **hooks:** end a finished subagent everywhere and say what resets a held commit ([#1451](https://github.com/Langspan/LangSpan.dev/issues/1451)) ([47191f1](https://github.com/Langspan/LangSpan.dev/commit/47191f1f57646fd1633fa4823bb437bc021fbe8c))
* **hooks:** end a finished subagent everywhere and say what resets a held commit ([#1451](https://github.com/Langspan/LangSpan.dev/issues/1451)) ([43ca2f2](https://github.com/Langspan/LangSpan.dev/commit/43ca2f2faddac884e14cf9512d6415600184c5a0))
* **release:** read the release app's key only in main-limited environments ([#1456](https://github.com/Langspan/LangSpan.dev/issues/1456)) ([7f00ac3](https://github.com/Langspan/LangSpan.dev/commit/7f00ac3b48c8b56a2e0337c101b5d535ed8006bd))

## [0.58.0](https://github.com/Langspan/LangSpan.dev/compare/v0.57.2...v0.58.0) (2026-12-12)


### Features

* **ci:** retarget CI to main and delete the merge-queue reconcile machinery ([91bc507](https://github.com/Langspan/LangSpan.dev/commit/91bc50792611b8a36ac96526b4713820585dcb6c))
* **gate-checks:** port the hosted CI and GitHub scripts to gate-checks subcommands ([e0a7a43](https://github.com/Langspan/LangSpan.dev/commit/e0a7a43154c5619efb983d9df7ad1c4ff63ab69b))
* **gate-checks:** port the land gate's Python checks to gate-checks subcommands ([2eff518](https://github.com/Langspan/LangSpan.dev/commit/2eff518f1c490e30ee7a6d87f837b8cc9858dedc))
* **report:** add `langspan report ledger` and `langspan report touches` ([19e1e21](https://github.com/Langspan/LangSpan.dev/commit/19e1e21493870f62fd98c43eee13e7c85f14d31b))


### Bug fixes

* **bench:** wait for each coordinator's baseline read, not a shown peer ([5ca33bc](https://github.com/Langspan/LangSpan.dev/commit/5ca33bc9bd70c0acea383de6ce23c3979b7710b5))
* **ci:** keep the release parent's proof alive while platforms-green waits ([fec8b31](https://github.com/Langspan/LangSpan.dev/commit/fec8b3196a7d8872e203841646163ffde29d1749))
* **ci:** pin the main-red step line and name platforms-green in the threat model ([8863c8b](https://github.com/Langspan/LangSpan.dev/commit/8863c8bc8957fce26678705fc04726b883b1b352))
* **land:** name the branch the landing pushed to ([06106ce](https://github.com/Langspan/LangSpan.dev/commit/06106ce2607de71970d6d3ee242c607814a990bc))
* **promote:** stop requiring a Trunk hold check to qualify the queue ([ea6f76c](https://github.com/Langspan/LangSpan.dev/commit/ea6f76cc17a1f0720707c2c9f24f25473a80a41d))
* **push-hook:** read quote-split, nested, aliased and plumbing pushes ([f8086fc](https://github.com/Langspan/LangSpan.dev/commit/f8086fcb796cc823f028fdb81d2cbc3746fca958)), Fixes [#1412](https://github.com/Langspan/LangSpan.dev/issues/1412)
* **push-hook:** read quote-split, nested, aliased and plumbing pushes ([#1412](https://github.com/Langspan/LangSpan.dev/issues/1412)) ([d463360](https://github.com/Langspan/LangSpan.dev/commit/d4633604bb63b8b580763d55ce27c922ffabdf86))
* **tests:** use the shared git helper in the ledger report tests ([465c901](https://github.com/Langspan/LangSpan.dev/commit/465c901532e6d54948e8c3d50f731c2d25f979a3)), Fixes-main-red [#1449](https://github.com/Langspan/LangSpan.dev/issues/1449)

## [0.57.2](https://github.com/Langspan/LangSpan.dev/compare/v0.57.1...v0.57.2) (2026-12-11)


### Bug fixes

* **ci:** let superseded pull request runs end without a red badge ([88754bb](https://github.com/Langspan/LangSpan.dev/commit/88754bb68303e89506c686e2e03c4dc52f44d46d))
* **ci:** pass test integrity on promotions already on trunk ([0873533](https://github.com/Langspan/LangSpan.dev/commit/087353337944958d7d62c524bc8250391b1c3fb0))
* **ci:** run release pull requests in the full lane ([46a31d8](https://github.com/Langspan/LangSpan.dev/commit/46a31d8e5aaa153cc1a4ce378352c03e31b250ce))
* **ci:** treat a trunk commit without a finished run as pending in merge-queue reconcile ([7822fc3](https://github.com/Langspan/LangSpan.dev/commit/7822fc3ad828246dde0488d84b8707e90e89f417))
* **daemon:** let the host check read every workspace root ([2b227a3](https://github.com/Langspan/LangSpan.dev/commit/2b227a37899f14fe12449875c9dc29858c6a9cc6))
* **land:** read workspaces in every status view that resolves a workspace ([5b4063e](https://github.com/Langspan/LangSpan.dev/commit/5b4063ea75768d09389855bb6eec513c3cb600fc))
* **policy:** list the merge verdict and test integrity as gate files ([39fe8da](https://github.com/Langspan/LangSpan.dev/commit/39fe8da2eac9dbd97e7bb77118d0572dfd3af145))
* **policy:** list the promotion proof scripts and the test-integrity wheels as gate files ([89d70a1](https://github.com/Langspan/LangSpan.dev/commit/89d70a13d7417758b5c5acddb542dc3121b191da))
* **policy:** narrow hosted policy to publishing and gate enforcement ([0ea7f69](https://github.com/Langspan/LangSpan.dev/commit/0ea7f698de44dc7245bfcdab79395fba2d98bcad))
* **policy:** re-list the gate files review found and the shipped launcher ([8d78744](https://github.com/Langspan/LangSpan.dev/commit/8d787447483c861eefdb309d1e4e61854fb30af1))
* **release-smoke:** treat npm's own stack-trace paths as passed in, not a home leak ([5e154bc](https://github.com/Langspan/LangSpan.dev/commit/5e154bce9814812c878b86335bac342b15a8a8a4)), Fixes [#1433](https://github.com/Langspan/LangSpan.dev/issues/1433)

## [0.57.1](https://github.com/Langspan/LangSpan.dev/compare/v0.57.0...v0.57.1) (2026-12-11)


### Bug fixes

* **ci:** create the [@next](https://github.com/next) pre-release and its tag as the release app ([2a5fb55](https://github.com/Langspan/LangSpan.dev/commit/2a5fb553f626a0e353050ff68e0ba43fb9df9865)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **ci:** publish the [@next](https://github.com/next) tarball by its local path ([71bd1df](https://github.com/Langspan/LangSpan.dev/commit/71bd1df66d77ff601393ef57407f576718ba597d)), Refs [#1432](https://github.com/Langspan/LangSpan.dev/issues/1432)

## [0.57.0](https://github.com/Langspan/LangSpan.dev/compare/v0.56.0...v0.57.0) (2026-12-10)


### Features

* **admission:** refuse a swarm lead's write and name a worker to hand it to ([360ab6a](https://github.com/Langspan/LangSpan.dev/commit/360ab6a516c0347ad4fbea0db5382af51c79dddd))
* **ci:** close a trunk-red issue once its repair is green on trunk ([3d01a98](https://github.com/Langspan/LangSpan.dev/commit/3d01a9881658d722742d9f643b8db062535b9ec4))
* **doctor:** report checkouts, build caches and heavy builds ([e7ebbdc](https://github.com/Langspan/LangSpan.dev/commit/e7ebbdca409c962cbd139724c10d59f1bee7c111)), Refs [#1249](https://github.com/Langspan/LangSpan.dev/issues/1249)
* **gate-checks:** cap the number of Python files and let it only go down ([a2346fb](https://github.com/Langspan/LangSpan.dev/commit/a2346fb1d64ee8a889058dd57aeee351f4404066))
* **gate-checks:** cap the size of CLAUDE.md and AGENTS.md ([e15b6a1](https://github.com/Langspan/LangSpan.dev/commit/e15b6a1f4ab63839a3736467f7c54cd99145cf5b))
* **gate-checks:** fail closed when file ceilings cannot be verified ([8af2860](https://github.com/Langspan/LangSpan.dev/commit/8af2860a18e435532028e1f4d970c6b38587ce1e)), Refs [#1421](https://github.com/Langspan/LangSpan.dev/issues/1421)
* **gate-checks:** fail closed when file ceilings cannot be verified ([4a76306](https://github.com/Langspan/LangSpan.dev/commit/4a7630603f1f6af47a5a8fd92dd626e58e77b2ff))
* **gate-checks:** refuse a file ceiling raised above its base ([149f1ed](https://github.com/Langspan/LangSpan.dev/commit/149f1edd0eafa1eba09fa42ded42b53ed86234cd))
* **owner:** confirm an owner-only command at the terminal ([8ae8dc2](https://github.com/Langspan/LangSpan.dev/commit/8ae8dc2aa9b292ecf463dd440dff2981d4818a37)), Fixes [#1267](https://github.com/Langspan/LangSpan.dev/issues/1267)
* **release:** packaged-binary smoke test and verification summary ([7126a92](https://github.com/Langspan/LangSpan.dev/commit/7126a925e4ddfdc404d3b85404f558676bc18e8b)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **release:** upgrade smoke test with a 0.56.0 golden store, and perf ratchets ([66da1a9](https://github.com/Langspan/LangSpan.dev/commit/66da1a904f863e5bd699025d352be2486a8597d5)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **setup:** offer a quarantine when setup creates the landing policy ([9cfbb13](https://github.com/Langspan/LangSpan.dev/commit/9cfbb131549a013fcdbbb952c187f103459be089))
* **setup:** show an adopted policy's quarantine and how to add one ([45bd31c](https://github.com/Langspan/LangSpan.dev/commit/45bd31cca3936896bbb243f1e1c228dc5e577d51)), Fixes [#1204](https://github.com/Langspan/LangSpan.dev/issues/1204)
* **swarm:** start the lead without work tools where its host allows ([5fe192c](https://github.com/Langspan/LangSpan.dev/commit/5fe192c091b7bb151e76982f7a0bf0da4e428802))


### Bug fixes

* **ci:** cut [@next](https://github.com/next) only from trunk, one at a time, behind trunk-only environments ([4204bc6](https://github.com/Langspan/LangSpan.dev/commit/4204bc6c6087472230a968ded8a03f313652c75c)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **ci:** keep the trunk-red close from racing a red report ([9850057](https://github.com/Langspan/LangSpan.dev/commit/98500574301d71fb312780cf353d79a35e51a33d))
* **ci:** never cancel a started [@next](https://github.com/next) cut and tighten its gates ([4c5c1da](https://github.com/Langspan/LangSpan.dev/commit/4c5c1daceaad152ab7a6f1dbc33070e12705d126)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **cli:** build swarm_workspace on Windows without the Unix-only tmux module ([de6cc99](https://github.com/Langspan/LangSpan.dev/commit/de6cc9992aa2ceed7506cc7cbc5782eeef6fc039)), Fixes [#1404](https://github.com/Langspan/LangSpan.dev/issues/1404), Refs [#1399](https://github.com/Langspan/LangSpan.dev/issues/1399)
* **core:** follow up the claim history with the core suite's rules ([5d18a41](https://github.com/Langspan/LangSpan.dev/commit/5d18a41156afbc8db3dc566c11788bba7c82a008)), Refs [#1197](https://github.com/Langspan/LangSpan.dev/issues/1197)
* **demo:** wait for a teammate's publication to rise while watching ([3e2efd8](https://github.com/Langspan/LangSpan.dev/commit/3e2efd80a26c8ce2be46b7a2c2279d10ae22b45f)), Fixes [#1406](https://github.com/Langspan/LangSpan.dev/issues/1406), Refs [#1307](https://github.com/Langspan/LangSpan.dev/issues/1307)
* **doctor:** name a stale workspace's request IDs from its ID and root ([cebe182](https://github.com/Langspan/LangSpan.dev/commit/cebe1825490d2dd8f4ec264b68f181afa1d77dac)), Fixes [#1267](https://github.com/Langspan/LangSpan.dev/issues/1267)
* **doctor:** report unpinned user entries that XDG_STATE_HOME sends elsewhere ([0a12e76](https://github.com/Langspan/LangSpan.dev/commit/0a12e769568ee5df7056605f1dc1238f900ee66f)), Fixes [#1410](https://github.com/Langspan/LangSpan.dev/issues/1410)
* **gate-checks:** fail closed on a deleted ceilings table with no base ([f2afe60](https://github.com/Langspan/LangSpan.dev/commit/f2afe60c18619d97b1c0fbfcecb8621f920ffbc3)), Refs [#1421](https://github.com/Langspan/LangSpan.dev/issues/1421)
* **gate-checks:** fail closed on a deleted ceilings table with no base ([6bed847](https://github.com/Langspan/LangSpan.dev/commit/6bed847c2ce73bec0e4df8e045d36a373d6acb0a))
* **gate:** build each gate-checks key in its own target directory ([8437b52](https://github.com/Langspan/LangSpan.dev/commit/8437b52762fc330240e850f3e622ba2594a476d9))
* **gate:** match Python's Unicode word rules in gate-checks ([7bd5fbc](https://github.com/Langspan/LangSpan.dev/commit/7bd5fbc0142f14b06ac24e5d3a1db7b85398deba))
* **hook:** name a Git warning as one, and the timeout test for what it checks ([1d7cd1b](https://github.com/Langspan/LangSpan.dev/commit/1d7cd1bdebf8a06a68aeff8a96d329fd5271cfa2)), Refs [#1402](https://github.com/Langspan/LangSpan.dev/issues/1402)
* **hook:** observe a shell call that starts with cd in that checkout ([35d05fb](https://github.com/Langspan/LangSpan.dev/commit/35d05fbfcd8b9f8a8c489be4d7fd42ba4f0d02e8)), Fixes [#1408](https://github.com/Langspan/LangSpan.dev/issues/1408)
* **hook:** report a Git timeout, not a missing repository ([249803d](https://github.com/Langspan/LangSpan.dev/commit/249803d969742acea6371185d2627d02a9b81b24)), Fixes [#1402](https://github.com/Langspan/LangSpan.dev/issues/1402)
* **install:** keep trunk's blank line when nothing was appended to the Codex block ([86f745d](https://github.com/Langspan/LangSpan.dev/commit/86f745d9acc46767e99e068ab5d21c0abb246f38)), Fixes [#1333](https://github.com/Langspan/LangSpan.dev/issues/1333)
* **install:** leave the default state directory out of user entries ([b418d70](https://github.com/Langspan/LangSpan.dev/commit/b418d70add5e40c4989fb267a04f75d9be00e16f)), Fixes [#1348](https://github.com/Langspan/LangSpan.dev/issues/1348)
* **install:** recognize LangSpan's Codex block when tables are appended inside it ([dc242fa](https://github.com/Langspan/LangSpan.dev/commit/dc242faf8f47189314f0d9f6bafa1a1fb48f45c7)), Fixes [#1333](https://github.com/Langspan/LangSpan.dev/issues/1333)
* **integrate:** give each temporary checkout a fresh directory and show Git's reason ([49fd19b](https://github.com/Langspan/LangSpan.dev/commit/49fd19b9385ef17933389fcbbe18ddb28ddbaa0e)), Fixes [#1386](https://github.com/Langspan/LangSpan.dev/issues/1386)
* **integrate:** keep the owned temporary directory until it is dropped ([1fd0ee5](https://github.com/Langspan/LangSpan.dev/commit/1fd0ee5ce50284689cb7edf31acdbf4575867e2d)), Refs [#1386](https://github.com/Langspan/LangSpan.dev/issues/1386)
* **landing:** read land.json keys from later releases without refusing every landing ([8716baf](https://github.com/Langspan/LangSpan.dev/commit/8716bafe69856b2e493bd3752fdf021639c4eb92)), Fixes [#1202](https://github.com/Langspan/LangSpan.dev/issues/1202)
* **landing:** remove direct landing receipts once their landing ages out ([c3071fd](https://github.com/Langspan/LangSpan.dev/commit/c3071fdb3413d51a81921fd790d54c22e260520f)), Fixes [#1413](https://github.com/Langspan/LangSpan.dev/issues/1413)
* **landing:** save a direct landing's push before making it ([944f91b](https://github.com/Langspan/LangSpan.dev/commit/944f91b6d2e824073b4c93ed9ded33cb70427e64)), Fixes [#1196](https://github.com/Langspan/LangSpan.dev/issues/1196)
* **npm:** pin SemVer prerelease archives such as [@next](https://github.com/next) builds ([dfe1cab](https://github.com/Langspan/LangSpan.dev/commit/dfe1cab7fe57aeb7931942cfeb2f96482a9cec01)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **owner:** per-request, short-lived terminal confirmations; check auto ([9b53ddd](https://github.com/Langspan/LangSpan.dev/commit/9b53dddcc618e341c4b81b2175b6037793be8423)), Fixes [#1267](https://github.com/Langspan/LangSpan.dev/issues/1267)
* **owner:** request IDs within the cap, bounded terminal tests, prompt ([a7a8c59](https://github.com/Langspan/LangSpan.dev/commit/a7a8c5938cd9776c21ef11d8a7987cbac16ed9e5)), Fixes [#1267](https://github.com/Langspan/LangSpan.dev/issues/1267)
* **promote:** record a merge-back gate that ran no check as inconclusive ([62ac061](https://github.com/Langspan/LangSpan.dev/commit/62ac0612bd37a2c1d3abe5e0f69a390a1dc39431)), Fixes [#1361](https://github.com/Langspan/LangSpan.dev/issues/1361)
* **remote:** back off when the remote's URL cannot be read ([0476523](https://github.com/Langspan/LangSpan.dev/commit/0476523a8fd7fa8727e12822219a52b3f4782f37)), Refs [#1307](https://github.com/Langspan/LangSpan.dev/issues/1307)
* **remote:** clear baselines while disabled and read the URL before fetching ([9f2b0fb](https://github.com/Langspan/LangSpan.dev/commit/9f2b0fbf74acf79750aac272b6ded03710d7836e)), Refs [#1307](https://github.com/Langspan/LangSpan.dev/issues/1307)
* **remote:** reset freshness baselines on re-enable and after the horizon ([4d67f11](https://github.com/Langspan/LangSpan.dev/commit/4d67f11ad316807112baeaa006d17f1e137a9ecf)), Refs [#1307](https://github.com/Langspan/LangSpan.dev/issues/1307)
* **remote:** show a teammate only after watching its sequence advance ([460985d](https://github.com/Langspan/LangSpan.dev/commit/460985dd649d4ac18745aeb90fc6cd97f16134dc)), Fixes [#1307](https://github.com/Langspan/LangSpan.dev/issues/1307)
* **setup:** keep a racing quarantine file and restore land skill text ([cd63c1b](https://github.com/Langspan/LangSpan.dev/commit/cd63c1b1a64bd344ef015f0f80d17a877c770584))
* **shell:** read `--super-prefix` as a Git option that takes a value ([57c2056](https://github.com/Langspan/LangSpan.dev/commit/57c2056f35742b1936f72a18b62726d0198ed95c))
* **shell:** read a `+` option and a wrapped interpreter as inline code ([b17407c](https://github.com/Langspan/LangSpan.dev/commit/b17407cbe8d40315dc59866d9b9d1eaaca74162c))
* **shell:** read any interpreter option as possible inline code ([4c2b991](https://github.com/Langspan/LangSpan.dev/commit/4c2b9911b743d8420b988a6499419c7f77f9a7ac))
* **shell:** read only the first wrapped interpreter word ([a02cc37](https://github.com/Langspan/LangSpan.dev/commit/a02cc376daa721ce2ed9f2bc4c210f942a111380))
* **shell:** refuse a wrapped git whose words hold an expansion ([8730ef2](https://github.com/Langspan/LangSpan.dev/commit/8730ef2dd9b994147fbe7fb620c7a8898287360a))
* **shell:** trigger the push hook only on a real git push ([3443346](https://github.com/Langspan/LangSpan.dev/commit/3443346f0e342f313324e51ce8e476b466d053e4))
* **store:** let an [@next](https://github.com/next) build reopen the store it created ([fdf1182](https://github.com/Langspan/LangSpan.dev/commit/fdf11821be3a151608054dbd711d529f4b88e11d)), Refs [#1409](https://github.com/Langspan/LangSpan.dev/issues/1409)
* **store:** settle a retry of an unreadable receipt from the event log ([3f36bba](https://github.com/Langspan/LangSpan.dev/commit/3f36bbae3b1e1b0cba360cd9b4e6502101390d01)), Fixes [#1352](https://github.com/Langspan/LangSpan.dev/issues/1352)
* **store:** settle only receipts with logged effects and a whole prepared form ([2e76ef3](https://github.com/Langspan/LangSpan.dev/commit/2e76ef3b71e83deb0d7a7d3852bd112b7aaab5da)), Refs [#1352](https://github.com/Langspan/LangSpan.dev/issues/1352)
* **swarm:** accept a late verify only while nobody claimed the task since ([b3bb807](https://github.com/Langspan/LangSpan.dev/commit/b3bb8073d8d80e862a53b0e9226f74011be1137e)), Refs [#1197](https://github.com/Langspan/LangSpan.dev/issues/1197)
* **swarm:** resolve the start's workspace within the test call budget ([1c8fb77](https://github.com/Langspan/LangSpan.dev/commit/1c8fb77d268a07f30af68c3638b836a983179afe)), Refs [#1399](https://github.com/Langspan/LangSpan.dev/issues/1399)
* **swarm:** wait 5 s for the pane lock and name only a live holder ([762fee2](https://github.com/Langspan/LangSpan.dev/commit/762fee2f59e434fd7f5bc16e4b7650d5c816e86b)), Refs [#1403](https://github.com/Langspan/LangSpan.dev/issues/1403)
* **swarm:** wait briefly for the pane lock in stop and name its holder ([0e8d3e3](https://github.com/Langspan/LangSpan.dev/commit/0e8d3e390067b64123ec24ed3f3089ed28f61c19)), Fixes [#1403](https://github.com/Langspan/LangSpan.dev/issues/1403)
* **tmux:** confirm each tagged pane when returning to a swarm ([b4cfba4](https://github.com/Langspan/LangSpan.dev/commit/b4cfba4d63c91d924915bf31523c0f45ef121304)), Fixes [#1315](https://github.com/Langspan/LangSpan.dev/issues/1315)
* **tmux:** skip a swarm pane that closed before it was confirmed ([b439e61](https://github.com/Langspan/LangSpan.dev/commit/b439e61ad54ac74bf8d80197588f35ae953f85ed)), Refs [#1315](https://github.com/Langspan/LangSpan.dev/issues/1315)


### Performance

* **gate:** run ratchets and content checks from a cached Rust binary ([de8cf66](https://github.com/Langspan/LangSpan.dev/commit/de8cf666e8e43697d941e8a8ae1ea71fed654382))
* **gate:** view each haystack once in gate-checks ([ff29664](https://github.com/Langspan/LangSpan.dev/commit/ff29664bc64185c9a999cbfe695af8b4abd9dba2)), Fixes [#1398](https://github.com/Langspan/LangSpan.dev/issues/1398)

## [0.56.0](https://github.com/Langspan/LangSpan.dev/compare/v0.55.0...v0.56.0) (2026-12-10)


### Features

* **claude:** close a trunk-red issue only on green trunk CI ([e7eea45](https://github.com/Langspan/LangSpan.dev/commit/e7eea459b4c7e13f076eccd6cad3aa91b7d77b26))
* **claude:** close issues as completed only on green trunk CI ([ae390ab](https://github.com/Langspan/LangSpan.dev/commit/ae390ab3961cdc1a80faeae19131bc8dffde1832))
* **land-gate:** let only real reverts land while trunk is red ([3136237](https://github.com/Langspan/LangSpan.dev/commit/3136237965f8856d731fe4d25f36b338ca5100ea))
* **land-gate:** refuse a Tier 1 landing while trunk-red is open ([8cd211c](https://github.com/Langspan/LangSpan.dev/commit/8cd211ccf1969f895cde1ad3b20e6f0ebf3de747))
* **ratchets:** fail only when a count rises; tighten nightly ([4562cd5](https://github.com/Langspan/LangSpan.dev/commit/4562cd504b537b717ea004270d836ae0ed598228))
* **ratchets:** tighten ceiling tables and lib-aliases; fix docstring ([8ac0349](https://github.com/Langspan/LangSpan.dev/commit/8ac034957bdbddc64141b86d296f38adc06c37ff))
* **test-integrity:** add a tree-sitter parse engine for Rust diffs ([1038d8e](https://github.com/Langspan/LangSpan.dev/commit/1038d8ecb8af1f3bffa356ac803430a5833f465a))
* **test-integrity:** close the parse engine's misses and fail closed when it is required ([50b207f](https://github.com/Langspan/LangSpan.dev/commit/50b207f4a96c307145be325e2f4c883572955792))
* **test-integrity:** close the parse engine's remaining holes and measure noise ([f7c4cf1](https://github.com/Langspan/LangSpan.dev/commit/f7c4cf1e7f5bdc0a05bbdb2b8d1f90e95eb946e8))
* **test-integrity:** require human approval of flagged changes ([2182cb5](https://github.com/Langspan/LangSpan.dev/commit/2182cb53f80fd922cddb79e1e0dcc852af39e971))


### Bug fixes

* **claude:** close no issue past the guard by newline, flags or a crash ([455e9b4](https://github.com/Langspan/LangSpan.dev/commit/455e9b413fdf8de72327557be3493cf0d8aa00fd))
* **claude:** join split words, read GraphQL files and skip heredoc data ([2ef0de9](https://github.com/Langspan/LangSpan.dev/commit/2ef0de94f97b7b915c713d50f97971cd21e4ebcf))
* **claude:** parse heredoc bodies as part of the command again ([95ffafc](https://github.com/Langspan/LangSpan.dev/commit/95ffafcf1763eaed8e85474c1558cae0463a8e2b))
* **claude:** read continued lines, JSON bodies and comments in closes ([2a0aff7](https://github.com/Langspan/LangSpan.dev/commit/2a0aff7a36e7b74e6bd8a0d9acb5b28e46cb3b46))
* **claude:** resolve heredoc bodies once, by where each one goes ([3597cb3](https://github.com/Langspan/LangSpan.dev/commit/3597cb34ec07153958c7b9f659f91f12cd63fe80))
* **land-gate:** accept only exact reverts of the commit the issue names ([71cb887](https://github.com/Langspan/LangSpan.dev/commit/71cb8874b2f6b20bacf53d048515f9f51e45a801))
* **land-gate:** give cargo the caller's empty SDKROOT back ([5bbb228](https://github.com/Langspan/LangSpan.dev/commit/5bbb2281bdb41abd9430655e005fdd648b05bb5f))
* **land-gate:** judge trunk-red reverts by the bot's reports and real floors ([be7e1c1](https://github.com/Langspan/LangSpan.dev/commit/be7e1c1201eb9b82e39f2261bc513f3c69d13133))
* **land-gate:** keep SDK paths a Tier 1 caller exported itself ([34a16fd](https://github.com/Langspan/LangSpan.dev/commit/34a16fd6069b4fb1085f57e3597b615b11fe31a6))
* **land-gate:** look past macOS runs that tested no trunk commit ([15e91aa](https://github.com/Langspan/LangSpan.dev/commit/15e91aa707ffe41bfcd0378358dc5aebdd8f2353))
* **land-gate:** precheck ratchets and content-check from their own lanes ([b9ee6e9](https://github.com/Langspan/LangSpan.dev/commit/b9ee6e9066f9e9e34f1f7af7bf278ddd886cc926))
* **land-gate:** stop at once on trunk-red and mark declared repairs ([bdb6e57](https://github.com/Langspan/LangSpan.dev/commit/bdb6e576648b2b4e5cc7d49cc8069fea07eda083))
* **land-gate:** stop early only on an open trunk-red issue ([0b6455f](https://github.com/Langspan/LangSpan.dev/commit/0b6455f5639dd640afa258e117d5391057f0f801))
* **land-tier1:** give the parse engine a 3.0 s deadline in Tier 1 ([c7f9a6a](https://github.com/Langspan/LangSpan.dev/commit/c7f9a6a9b2ebf3b74f000ece41c32fce255a5d85))
* **landing:** classify a refused write from Git's porcelain status ([6a17dd4](https://github.com/Langspan/LangSpan.dev/commit/6a17dd4cc94612919da3aa6b46135a1de8921ccd))
* **landing:** clear a refused landing's pending write so its retry lands ([#1385](https://github.com/Langspan/LangSpan.dev/issues/1385)) ([bee739c](https://github.com/Langspan/LangSpan.dev/commit/bee739c25f25cde62fb6e0231b205b75da1f7160))
* **landing:** retry a refused write as before when its ancestry is unknown ([c64e2a0](https://github.com/Langspan/LangSpan.dev/commit/c64e2a0ac39847412ed13b85b0c12c636e1ca6fa))
* **landing:** trust a porcelain status only when it is the destination's one line ([8bfd0ea](https://github.com/Langspan/LangSpan.dev/commit/8bfd0ea790d688de597905a09509acc0a16f5896))
* **store:** leave a refused WAL-mode store without new sidecar files ([97ea086](https://github.com/Langspan/LangSpan.dev/commit/97ea0862436fa18416d6d41c4dbbc00c43640c82))
* **test-integrity:** condition macro arguments, && and ||, redefinitions, exits ([c420f91](https://github.com/Langspan/LangSpan.dev/commit/c420f9150944789c56a358029cb92e0f012a3311))
* **test-integrity:** distrust redefined macros, macro conditions, divergence ([b1ef970](https://github.com/Langspan/LangSpan.dev/commit/b1ef970a317f1e50386c44fae9a6752f4d679925))
* **test-integrity:** drop callee excuse, look up invokers repo-wide, guard macros ([97fa294](https://github.com/Langspan/LangSpan.dev/commit/97fa294753b0ac8e62bf35846440d699d6aa07fc))
* **test-integrity:** flag renames that a nextest name filter can see ([0356cac](https://github.com/Langspan/LangSpan.dev/commit/0356cac0d39467822ebd42504cb6c7403c1b1fd9))
* **test-integrity:** match crate-defined invokers by call style and arity ([41115bd](https://github.com/Langspan/LangSpan.dev/commit/41115bdbea227f4af00206a262b7b5e7bf611ab6))
* **test-integrity:** never delete a venv setup could not put back ([d30406c](https://github.com/Langspan/LangSpan.dev/commit/d30406ccef66ae0514e4f2ec131d186278fd9f60))
* **test-integrity:** refuse setup on an interpreter without a pinned wheel ([b17ef44](https://github.com/Langspan/LangSpan.dev/commit/b17ef44c737ca64337f66dc4f87225a85eddae84))
* **test-integrity:** stage the setup venv and refuse more unsupported interpreters ([34d7dd9](https://github.com/Langspan/LangSpan.dev/commit/34d7dd9aa3346b815f10426dcbfd8ea925e87bca))
* **test-integrity:** stop excusing weakened moves and edits, run closures by allowlist ([8c4dc2a](https://github.com/Langspan/LangSpan.dev/commit/8c4dc2acad24613138b705750d1b10937b2e5756))
* **test-integrity:** trust moves and invokers only when the callee is the one meant ([ded3398](https://github.com/Langspan/LangSpan.dev/commit/ded3398b699cc8e9ca50a976a6f9424989885e73))
* **test-integrity:** union both engines and make the parse engine deterministic ([a4562d4](https://github.com/Langspan/LangSpan.dev/commit/a4562d43873900af7d0224a535a4328560b3e1f6))


### Performance

* **land-gate:** give ratchets 20 s in Tier 1 ([766e181](https://github.com/Langspan/LangSpan.dev/commit/766e181d2e72ac116be025badc4ba39a589ed8e6))
* **land-gate:** run gate cargo without the Xcode python shim's SDK paths ([6fbf5b9](https://github.com/Langspan/LangSpan.dev/commit/6fbf5b90937835edebcc77dd8f7f710194e54b8b))
* **land-gate:** run ratchets and content-check in lanes of their own ([77b7263](https://github.com/Langspan/LangSpan.dev/commit/77b72637e8fed3935eec75a21e6d26818d769b40))
* **land-gate:** run the precheck's static lanes in parallel ([7d371a5](https://github.com/Langspan/LangSpan.dev/commit/7d371a59b431a0a4c93bf10fc8bd8d0240d0c44a))
* **test-integrity:** skip the macro-return walk for statements without return ([18b9163](https://github.com/Langspan/LangSpan.dev/commit/18b9163ab1ab3c687557edfd3ac758637f4d4bff))


### Build and dependencies

* **cargo:** keep only line tables in dev debug info ([733c35e](https://github.com/Langspan/LangSpan.dev/commit/733c35e9d8bc229f18568ae07d95f7ddeddc6a89))

## [0.55.0](https://github.com/Langspan/LangSpan.dev/compare/v0.54.0...v0.55.0) (2026-12-09)


### ⚠ BREAKING CHANGES

* **store:** Stores last written before 0.53.0 (or with an unfinished 0.53 upgrade) are refused on open and in doctor; stop the daemon and move state.sqlite3 (and state.sqlite3-wal, state.sqlite3-shm if present) aside.
* **store:** stores last written before 0.53.0 are refused and must be moved aside
* **store:** Move aside only `state.sqlite3`, `state.sqlite3-wal` and `state.sqlite3-shm`. Never move the whole state directory. 0.55.0 still reads the other files in it, including `config.json`, `graph.sqlite3`, the landing queue (`land-queue/`), recipes and WebSocket client tokens.

### Features

* **checks:** enforce Convention or existing check file on principle rows ([9344ee8](https://github.com/Langspan/LangSpan.dev/commit/9344ee80caaf4cdc89cc0e824f29d2212237b331))
* connect agy call observations to the pane watcher ([ad1d4aa](https://github.com/Langspan/LangSpan.dev/commit/ad1d4aa46e8b559c670fa07380442c278fcee2fe)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* flag inferred permission waits in swarm panes ([d84ef54](https://github.com/Langspan/LangSpan.dev/commit/d84ef544376fa00c094bad954e024fbcd94bbf50)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **ratchets:** cap lint suppressions in test code at today's count ([8fcb666](https://github.com/Langspan/LangSpan.dev/commit/8fcb6669cb35d00470c2e45e3da979819d3e6275)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162)
* **ratchets:** catch JSON reaching stderr by any route ([01b9f89](https://github.com/Langspan/LangSpan.dev/commit/01b9f89189320a32073513ebf43af01f4a244865)), Fixes [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)
* **ratchets:** count cfg_attr(test, ...) suppressions as test code ([e00ea5e](https://github.com/Langspan/LangSpan.dev/commit/e00ea5e897ed01c49eacc2d733fd3d47dc17a7be)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162)
* **ratchets:** count comments in an HTML page's inline scripts ([0cad460](https://github.com/Langspan/LangSpan.dev/commit/0cad460a83dcca1aeb8fe0d7e3b68884c1f6cb3d)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162)
* **store:** enforce 0.53.0 store floor and record oldest_writer ([12259b0](https://github.com/Langspan/LangSpan.dev/commit/12259b0fddffd64ec5ad4445f641555f4e9e912d))
* **swarm:** offer Antigravity as a member or lead at start ([622e462](https://github.com/Langspan/LangSpan.dev/commit/622e462c75ff61e9335c100d91bc51f2857098fa)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **text:** add one shared single-write JSON log line helper ([7c49bca](https://github.com/Langspan/LangSpan.dev/commit/7c49bca8f63294a1233af596c06956a16d52c163)), Refs [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)


### Bug fixes

* **antigravity:** check project coverage before deferring user hooks ([49dab28](https://github.com/Langspan/LangSpan.dev/commit/49dab2858fb9669d12b6b4014646336f50601a3b)), Refs [#1339](https://github.com/Langspan/LangSpan.dev/issues/1339), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **antigravity:** give workspace hooks a distinct group ([4c62f13](https://github.com/Langspan/LangSpan.dev/commit/4c62f130dfb2d56f192c4f5fef07a868d76bf80a)), Refs [#1339](https://github.com/Langspan/LangSpan.dev/issues/1339), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **antigravity:** open allowed shell calls for wait inference ([8f2cb76](https://github.com/Langspan/LangSpan.dev/commit/8f2cb767166c261b5bdfc68c961c88a0c3f6630b)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **antigravity:** refuse unverifiable user hook commands ([fccbcd2](https://github.com/Langspan/LangSpan.dev/commit/fccbcd253262e0f869e125286584532840725f72)), Refs [#1339](https://github.com/Langspan/LangSpan.dev/issues/1339), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **antigravity:** verify user hooks before starting a swarm ([f8de8fd](https://github.com/Langspan/LangSpan.dev/commit/f8de8fd818c6bf8a8a3c9ac7015eb19595406bb0)), Refs [#1339](https://github.com/Langspan/LangSpan.dev/issues/1339), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **capture:** attach the recorder to the workspace group ([0ea4c54](https://github.com/Langspan/LangSpan.dev/commit/0ea4c54e0a773e1cda53b66d6b004f0c14fec926)), Refs [#1339](https://github.com/Langspan/LangSpan.dev/issues/1339), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **ci:** skip trunk-red only when the run itself is cancelled ([e744e81](https://github.com/Langspan/LangSpan.dev/commit/e744e81bd07bb5fcb1d67381c9246179b2c4238d)), Fixes [#1369](https://github.com/Langspan/LangSpan.dev/issues/1369)
* **daemon:** guard liveness worker against stale evidence and cursor skip ([157988a](https://github.com/Langspan/LangSpan.dev/commit/157988a45a609625e970ca2deaf892c9a2e6cc0f)), Refs [#1378](https://github.com/Langspan/LangSpan.dev/issues/1378)
* **daemon:** keep owner responsive and answer before client timeout ([183c398](https://github.com/Langspan/LangSpan.dev/commit/183c39881a8c264135ed797298aff6781ce480ca)), Refs [#1378](https://github.com/Langspan/LangSpan.dev/issues/1378)
* **dashboard:** recognize the inferred wait source ([2126d30](https://github.com/Langspan/LangSpan.dev/commit/2126d305e3a8d7971c643e352a376c240066074a)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **deps:** take serde 1.0.230 after 1.0.229 was yanked ([607c199](https://github.com/Langspan/LangSpan.dev/commit/607c19949dc01d0a5a524dcdb3076f43cbb4a8af)), Fixes [#1383](https://github.com/Langspan/LangSpan.dev/issues/1383)
* **dispatch:** skip a start line from before 0.29 instead of refusing the file ([f690c72](https://github.com/Langspan/LangSpan.dev/commit/f690c720bf238c7b2002052f62192ac0a15bc330))
* **fs:** rate-limit ENOTCONN peer_refused warnings ([dfffa46](https://github.com/Langspan/LangSpan.dev/commit/dfffa460dc75bb866c97f4b99f25451fc3f244c4)), Refs [#1378](https://github.com/Langspan/LangSpan.dev/issues/1378)
* **graph:** keep index_file::MAX_LINE_BYTES public for the fuzz target ([e709725](https://github.com/Langspan/LangSpan.dev/commit/e70972581c1e9fe5a5aa53956b95bcd401e225fc)), Refs [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)
* **hook:** drain stdin before refusing the Gemini CLI hook ([ad14041](https://github.com/Langspan/LangSpan.dev/commit/ad14041e965497ab8c32b73b8fcc6b6e2fe59f3c))
* **install:** keep pipe-to-sh text out of scripts/install.sh usage heredoc ([3ea8e00](https://github.com/Langspan/LangSpan.dev/commit/3ea8e00a4d1b0816b1b2deb59ef74d8fbf97294b))
* **landing:** remove a waiting batch entry from before 0.52.0 ([9ae5fdc](https://github.com/Langspan/LangSpan.dev/commit/9ae5fdc9a0c953e058f8f941d6d001c7a86f4df4))
* **log_line:** state when a line arrives whole and clean up on panic ([2f79a4e](https://github.com/Langspan/LangSpan.dev/commit/2f79a4e3861555be36fa993c3ccdba016b671cbb)), Refs [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)
* **log:** write every JSON stderr record through text::log_line ([afeb8f8](https://github.com/Langspan/LangSpan.dev/commit/afeb8f88d4e84cd482f4d8f86cc3070df37a80e3)), Refs [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)
* **observer:** drop "currently" from the non-Unix observer error ([7e66582](https://github.com/Langspan/LangSpan.dev/commit/7e66582b51370134aa8e454569b26b85572df218)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162), Refs [#875](https://github.com/Langspan/LangSpan.dev/issues/875), Refs [#962](https://github.com/Langspan/LangSpan.dev/issues/962)
* **process:** bound child wait in bounded::stop ([5585380](https://github.com/Langspan/LangSpan.dev/commit/55853804dd28b0a2fcd76143cbc803eeaf1a4459)), Refs [#1378](https://github.com/Langspan/LangSpan.dev/issues/1378)
* **process:** reap timed-out children on a detached thread in bounded::stop ([a746b5e](https://github.com/Langspan/LangSpan.dev/commit/a746b5eea32744452037a5ea0eae3937e70dbe35)), Refs [#1378](https://github.com/Langspan/LangSpan.dev/issues/1378)
* **promote:** give post-proof steps fresh named deadlines ([84145df](https://github.com/Langspan/LangSpan.dev/commit/84145dfbc16ce0d927b1401f7c76bf472bc48e26)), Fixes [#1364](https://github.com/Langspan/LangSpan.dev/issues/1364)
* **ratchets:** allow only the dashboard's own splice markers, and only in html ([917bb35](https://github.com/Langspan/LangSpan.dev/commit/917bb35e285dc68b7f22b8df1d187335d339f5fe)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162)
* **ratchets:** allow the dashboard's splice markers and read script elements exactly ([75a3f01](https://github.com/Langspan/LangSpan.dev/commit/75a3f018c98a7c28e5a8f6bcb2c752f3cb76fe96)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162)
* **ratchets:** follow crate and module aliases of serde_json ([ea49f3a](https://github.com/Langspan/LangSpan.dev/commit/ea49f3a2f4aa54e70b52af67f001060d9eaef69a)), Refs [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)
* **ratchets:** sharpen the stderr-JSON lint's routes and scopes ([d903aa1](https://github.com/Langspan/LangSpan.dev/commit/d903aa1087618f7bc0c6cb22f83ab99b493c5694)), Refs [#1382](https://github.com/Langspan/LangSpan.dev/issues/1382)
* **remote:** write worker JSON logs atomically and wait on full lines ([80108df](https://github.com/Langspan/LangSpan.dev/commit/80108df5cd903d5ef92b9ff146165703505b427b))
* **state:** advise changing repository files at their revision ([21e7980](https://github.com/Langspan/LangSpan.dev/commit/21e7980d3a96afb2a544e84730e124096029c4c2)), Refs [#333](https://github.com/Langspan/LangSpan.dev/issues/333)
* **state:** name newer-build records in landing and hook state ([592e8ed](https://github.com/Langspan/LangSpan.dev/commit/592e8ed31c4727a1065790610bd376a1ded6765b)), Refs [#333](https://github.com/Langspan/LangSpan.dev/issues/333)
* **state:** refuse landing and dispatch files a newer build wrote, naming the file ([80e279f](https://github.com/Langspan/LangSpan.dev/commit/80e279fff703da49222ad44a95f7db09bf04fa50)), Refs [#333](https://github.com/Langspan/LangSpan.dev/issues/333)
* **state:** refuse review, swarm, client and config files a newer build wrote ([bb559bb](https://github.com/Langspan/LangSpan.dev/commit/bb559bbd1714add3ecc5f9f3579ea6c0360e8037)), Refs [#333](https://github.com/Langspan/LangSpan.dev/issues/333)
* **store:** align newer-build refusal to move only store files aside ([4626d9d](https://github.com/Langspan/LangSpan.dev/commit/4626d9d90cd36c076d1e53ac19d7a4ace22423e0))
* **store:** check 0.53.0 floor read-only and make fresh create atomic ([9bdfd85](https://github.com/Langspan/LangSpan.dev/commit/9bdfd85c6feb4e686bd3abe5bad7a1c3122fa3fc))
* **swarm:** bind an agy member at its first invocation ([590e106](https://github.com/Langspan/LangSpan.dev/commit/590e106fe516bf9617ed3b79d4173afa70cf2744)), Fixes [#1347](https://github.com/Langspan/LangSpan.dev/issues/1347), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** create the call directory without unwrap ([8cfcac3](https://github.com/Langspan/LangSpan.dev/commit/8cfcac3c0e4b1b6baedfc3d85878d02f7829058c)), Refs [#1347](https://github.com/Langspan/LangSpan.dev/issues/1347), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** deliver a message to an agy member's reserved ID ([d43b7be](https://github.com/Langspan/LangSpan.dev/commit/d43b7bebb448e97ec39b2bbf43e7c546bf73da1c)), Refs [#1347](https://github.com/Langspan/LangSpan.dev/issues/1347), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** keep stopping when a pane-closed report is refused ([c1a14d2](https://github.com/Langspan/LangSpan.dev/commit/c1a14d2ea749845feec8cdb500bcc65b065b6fc0)), Refs [#1354](https://github.com/Langspan/LangSpan.dev/issues/1354), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** record the exit of each member whose pane swarm stop closes ([dc43e0d](https://github.com/Langspan/LangSpan.dev/commit/dc43e0d2f71e8a0c6a27ce7573e6069964dc3391)), Fixes [#1354](https://github.com/Langspan/LangSpan.dev/issues/1354), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** restore crate visibility for wait sources ([0112913](https://github.com/Langspan/LangSpan.dev/commit/01129134c965aff736bb64af9e34a47733ee076b)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** restore typed wait sources across clients ([be97ea5](https://github.com/Langspan/LangSpan.dev/commit/be97ea55adde477ca4e897f4d1df9c956dba3763)), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **swarm:** tell the lead of an agy join only when a worker joins ([1d25dfe](https://github.com/Langspan/LangSpan.dev/commit/1d25dfed6ac0433366da8e183cf343cb3fd120dd)), Refs [#1347](https://github.com/Langspan/LangSpan.dev/issues/1347), Refs [#1152](https://github.com/Langspan/LangSpan.dev/issues/1152)
* **tests:** import langspan::ipc::client after the alias removal ([03062ce](https://github.com/Langspan/LangSpan.dev/commit/03062cee11ca637b25d3642828f15e8cce877194))
* **tests:** restore the codex fixture's host lookup and tighten test deadlines ([b1d2f9c](https://github.com/Langspan/LangSpan.dev/commit/b1d2f9c5f6ed6dafcee0a5a88ea4361ff184be68))
* **tests:** set LANGSPAN_AUTOSTART=off in swarm launch and control fixtures ([7f5e34b](https://github.com/Langspan/LangSpan.dev/commit/7f5e34b53a899f18920489929855985cda34d805))
* **test:** warm daemon and bound debug hook budget under load ([4ec232d](https://github.com/Langspan/LangSpan.dev/commit/4ec232d8009c5d81a06d45244a5fe4ef92efcdf5))
* **typescript:** state that the client does not support Windows ([2dd72a8](https://github.com/Langspan/LangSpan.dev/commit/2dd72a83e71f86f19a68ee537bf639f456d659c2)), Refs [#1162](https://github.com/Langspan/LangSpan.dev/issues/1162)

## [0.54.0](https://github.com/Langspan/LangSpan.dev/compare/v0.53.1...v0.54.0) (2026-12-08)


### Features

* land 250 change(s) from trunk ([ec87756](https://github.com/Langspan/LangSpan.dev/commit/ec87756d09656f3cc50dee9ab35232f2d228b002))


### Bug fixes

* **ci:** approve expected decisions stored on the base, never candidate files ([c3f1f50](https://github.com/Langspan/LangSpan.dev/commit/c3f1f502ed0a96883d53e0f6508fa2357f2810de))
* **ci:** approve the owner's frozen decision changes from main ([e9e36dd](https://github.com/Langspan/LangSpan.dev/commit/e9e36dde119da875e5941e879fe4b678c985a649))
* **ci:** keep the decision approvals within the comment caps ([6df8a21](https://github.com/Langspan/LangSpan.dev/commit/6df8a210085329aa597fff6cc82ecf5ef7f3be1a))
* **ci:** let main approve a decision vector by its exact blob ([0db7a66](https://github.com/Langspan/LangSpan.dev/commit/0db7a66ffb7d7525257023904bdd2a0c35731405))
* **commit-mine:** format real hook timeout and fix hook test timing ([801aac2](https://github.com/Langspan/LangSpan.dev/commit/801aac290596d492690ed93eb5d877a36964d866))
* **content-check:** fail --committed when no base resolves ([a9cd5f6](https://github.com/Langspan/LangSpan.dev/commit/a9cd5f6caeccdabfd4520d88d3a0a41cd0647b2a))
* **content-check:** refuse agent session links in pull request text ([11f962e](https://github.com/Langspan/LangSpan.dev/commit/11f962ed148f459325e0f816ab936a6d3f414ae6))
* **knowledge-check:** keep required inputs strict and refuse a lone half ([55569b7](https://github.com/Langspan/LangSpan.dev/commit/55569b705a5dbf41b7c089803045229af27bebb4))
* **knowledge-check:** name each missing catalog skill instead of crashing ([f6e5c36](https://github.com/Langspan/LangSpan.dev/commit/f6e5c36ea5e24df686079fef884e58bdf44ad3d4))
* **knowledge-check:** protect every catalog ID, not a fixed subset ([4351f50](https://github.com/Langspan/LangSpan.dev/commit/4351f50fce8d4ce2a05ce97f3c001c8e2cf5a24c))
* **process:** give swarm stop five seconds for a process listing ([9cd90df](https://github.com/Langspan/LangSpan.dev/commit/9cd90df70106ef27ad9ed7967939b6e1aef95ecc))
* **scripts:** keep the hosted CI tool installer identical to main ([c1bfba9](https://github.com/Langspan/LangSpan.dev/commit/c1bfba9c66e0d550a61307776a7abe18cc20dfc1))
* **swarm:** wait for a new tmux pane process to lead its process group ([62af039](https://github.com/Langspan/LangSpan.dev/commit/62af0392d647d1c9b8cf28603c6aeda0fd0818e1))
* **test:** commit fixture sources before starting daemon in landing symbol tests ([bccf3de](https://github.com/Langspan/LangSpan.dev/commit/bccf3de177d3b93bad86bda39db62a5fbae024a0))
* **test:** publish fake claude heartbeat and child files atomically ([1099d1a](https://github.com/Langspan/LangSpan.dev/commit/1099d1aa0ae62e78f791504a19316da7784e98ea))


### Reverts

* drop the candidate-blob approval of the swarm vectors ([a724946](https://github.com/Langspan/LangSpan.dev/commit/a72494613a8ab9a6e2ba2cc6617b8dc30f1a8c31))

## [0.53.1](https://github.com/Langspan/LangSpan.dev/compare/v0.53.0...v0.53.1) (2026-12-07)


### Bug fixes

* **ci:** pin and verify the release generator checkout ([9be3875](https://github.com/Langspan/LangSpan.dev/commit/9be3875472dff57a3de8a957e66d26cdbbdc71ab))
* **deps:** take serde_json 1.0.157 for RUSTSEC-2026-0649 ([e225007](https://github.com/Langspan/LangSpan.dev/commit/e225007a12ede314288d4fe39986ce67e9f316c8)), Fixes [#1346](https://github.com/Langspan/LangSpan.dev/issues/1346)
* **release:** leave bare commit body references alone ([c7dc5f7](https://github.com/Langspan/LangSpan.dev/commit/c7dc5f723f468ba08504ce5d862171260fefbdb2))
* **release:** preserve issue directives in release pull requests ([41b1f0e](https://github.com/Langspan/LangSpan.dev/commit/41b1f0e1ab059575493cebe02737159ff0c12e29)), Fixes [#1328](https://github.com/Langspan/LangSpan.dev/issues/1328)

## [0.53.0](https://github.com/Langspan/LangSpan.dev/compare/v0.52.0...v0.53.0) (2026-12-06)


### Features

* **dispatch:** park repeated failures on matching inputs ([cd07e26](https://github.com/Langspan/LangSpan.dev/commit/cd07e26a2a954307a7595fa4a20e91e55c0d6733)), closes [#1231](https://github.com/Langspan/LangSpan.dev/issues/1231)
* **ratchets:** allow same-layer access to a specific role ([f23c673](https://github.com/Langspan/LangSpan.dev/commit/f23c67328997c3e1e9a6e81124d96a536403c2e5))
* **report:** count edits observed without admission ([27080f1](https://github.com/Langspan/LangSpan.dev/commit/27080f10531ba3e8b3f80558e2a2ead4f79c0ce4))
* **swarm:** add members to a running swarm ([27597ce](https://github.com/Langspan/LangSpan.dev/commit/27597cea556f65760b20723ab855830b51fb36ed)), closes [#1151](https://github.com/Langspan/LangSpan.dev/issues/1151)


### Bug fixes

* allow literal prose in push routing ([b1e2c96](https://github.com/Langspan/LangSpan.dev/commit/b1e2c9605207aab89e0993d1e4801c63dd77e754)), closes [#1316](https://github.com/Langspan/LangSpan.dev/issues/1316)
* **bench:** require confirmed admission before stand-in edits ([a67dcc9](https://github.com/Langspan/LangSpan.dev/commit/a67dcc98eee1141cdc2cd82098e8bb470a138151)), closes [#1292](https://github.com/Langspan/LangSpan.dev/issues/1292)
* bound daemon readiness in the graph import test ([6380857](https://github.com/Langspan/LangSpan.dev/commit/63808571210566510681a966e140c8db6d822d65)), closes [#1287](https://github.com/Langspan/LangSpan.dev/issues/1287)
* **dispatch:** park deterministic failures after transient reports ([08e93be](https://github.com/Langspan/LangSpan.dev/commit/08e93beeb8829e48eb51250cfc12a97ec34868f1)), closes [#1231](https://github.com/Langspan/LangSpan.dev/issues/1231)
* **hook:** reserve time to publish the shell edit mark ([e048594](https://github.com/Langspan/LangSpan.dev/commit/e0485944ada81cb008737aef2b637a70214c16e7))
* **hook:** retry transient pre-tool refusals within the original deadline ([c53d8c6](https://github.com/Langspan/LangSpan.dev/commit/c53d8c635c2846f26931e11e06b17b7c68d91ddd))
* **hook:** skip backoff when another attempt cannot start ([7b03320](https://github.com/Langspan/LangSpan.dev/commit/7b03320dcfc78c8a8c18b814bb336166395366e5))
* **landing:** accept a verified repair of a followed push ([a43abcd](https://github.com/Langspan/LangSpan.dev/commit/a43abcdb2e328c8ac18c382508a0311fe7a0b7d3))
* **landing:** dispatch promotion when a push is confirmed ([178b15d](https://github.com/Langspan/LangSpan.dev/commit/178b15d3bc2ef993e647934b72c5137f7d1fe227))
* **landing:** mark a synchronised follower receipt terminal ([316a811](https://github.com/Langspan/LangSpan.dev/commit/316a811cd4bf23393f8cfbce31999696cd720de1))
* refuse push text executed through shell input and builtins ([53b63d9](https://github.com/Langspan/LangSpan.dev/commit/53b63d91596cdceccb21272b86ce183f9891d674)), closes [#1316](https://github.com/Langspan/LangSpan.dev/issues/1316)
* **remote:** publish completed writes across registered worktrees ([b4debad](https://github.com/Langspan/LangSpan.dev/commit/b4debadb201ebe8ebe05b9198e7e804007c08e46)), closes [#1308](https://github.com/Langspan/LangSpan.dev/issues/1308)
* **replay:** record known unadmitted edit counts in snapshots ([e48f637](https://github.com/Langspan/LangSpan.dev/commit/e48f637a0f36751c4e0be16953c663fa42249b86))
* **skill:** restore the shipped instructions for agents ([e4df307](https://github.com/Langspan/LangSpan.dev/commit/e4df30775e21fd5b57396f9fe6fe0a107275fdc5))
* **test:** isolate land gate checkouts per fixture ([3fba913](https://github.com/Langspan/LangSpan.dev/commit/3fba9137b553680f479911a3563c9a45ca40a156)), closes [#1293](https://github.com/Langspan/LangSpan.dev/issues/1293)
* **test:** skip occupied land gate fixture directories ([dbe0eea](https://github.com/Langspan/LangSpan.dev/commit/dbe0eead77ae0ea0738d0fb62e99cb9fa57fad8a))
* **test:** wait for the recovery owner before fixture cleanup ([f6a5f98](https://github.com/Langspan/LangSpan.dev/commit/f6a5f980db735cb0dfdb0cd007e8a1d71faec14b)), closes [#1293](https://github.com/Langspan/LangSpan.dev/issues/1293)


### Reverts

* restore the shipped agent skill ([4285bf2](https://github.com/Langspan/LangSpan.dev/commit/4285bf2d0041c73b0c3d974228939936473efd91))

## [0.52.0](https://github.com/Langspan/LangSpan.dev/compare/v0.51.0...v0.52.0) (2026-12-06)


### Features

* **delivery:** check landing policy before review ([6681fd5](https://github.com/Langspan/LangSpan.dev/commit/6681fd5e278b5b2d746f4d669434da90dc72df44))
* **gate:** enforce documentation test read sets on macOS ([c92f698](https://github.com/Langspan/LangSpan.dev/commit/c92f698b4ac268fe4ff7d948ee8202e48f87d007)), closes [#1185](https://github.com/Langspan/LangSpan.dev/issues/1185)
* **landing:** submit reviewed worker commits on acceptance ([9537c5e](https://github.com/Langspan/LangSpan.dev/commit/9537c5eda9f966a46df7a55aad96bbbf260fdc2d)), closes [#1241](https://github.com/Langspan/LangSpan.dev/issues/1241)
* **promote:** disarm red snapshots and verify the repaired tree ([959169a](https://github.com/Langspan/LangSpan.dev/commit/959169afc0b5190cee466d4aa342f6303245a059))
* **promote:** qualify and reconcile main merge queue entries ([11fafbf](https://github.com/Langspan/LangSpan.dev/commit/11fafbf7d91cb2591a7307789b2fdc27c9f04394))
* report where changes wait between submission and merge ([62f6220](https://github.com/Langspan/LangSpan.dev/commit/62f6220cc22a203d4efda48cf244e41c547537f3)), closes [#1199](https://github.com/Langspan/LangSpan.dev/issues/1199)
* start Claude Code swarms from the terminal interface ([7250df3](https://github.com/Langspan/LangSpan.dev/commit/7250df391a2d6ab183fb94029ce446f4e8777ced)), closes [#1146](https://github.com/Langspan/LangSpan.dev/issues/1146)
* **swarm:** keep a restarted member's role and tasks ([7d4bc12](https://github.com/Langspan/LangSpan.dev/commit/7d4bc12d6408f6a476bbac24976a886ad6d54ba5))
* **swarm:** register and preflight interactive Codex panes ([a87a959](https://github.com/Langspan/LangSpan.dev/commit/a87a9590e5ca9003b87b6d174670d3e9fe6c16a0))
* **swarm:** return to the recorded terminal session ([13f1190](https://github.com/Langspan/LangSpan.dev/commit/13f119006482e04ca184b672670d59a33d9ef7de))
* **tui:** choose a swarm host for each pane ([ff60e5f](https://github.com/Langspan/LangSpan.dev/commit/ff60e5f71ed9928f91ed75a32f153d56115b9a18))


### Bug fixes

* align shipped agent guidance with host setup and CLI outcomes ([c811538](https://github.com/Langspan/LangSpan.dev/commit/c8115381903a1ddf49427deca4117d73fb1482d8))
* check model references on every tier 1 invocation ([3efe61c](https://github.com/Langspan/LangSpan.dev/commit/3efe61cb89f08b25e7590744e6d7ed8858db2bee))
* **ci:** authenticate frozen decision oracle fetches ([d43ef86](https://github.com/Langspan/LangSpan.dev/commit/d43ef86ffa00eaefa5153a95d07b22739ad3f69a))
* **ci:** reserve the hold check name for queue admission ([00bcd68](https://github.com/Langspan/LangSpan.dev/commit/00bcd688dcb6618134c6e7ad6b1c2fc6c91c19fd))
* **cli:** keep Ember’s state visible in compact setup headers ([5a1972f](https://github.com/Langspan/LangSpan.dev/commit/5a1972f55880c80cc592779151606a62cc8902e7)), closes [#1150](https://github.com/Langspan/LangSpan.dev/issues/1150)
* **codex:** report permission requests from swarm panes ([899564f](https://github.com/Langspan/LangSpan.dev/commit/899564f78f19eda86bb262eed8171392fefa60bd))
* **conformance:** keep the reply timeout private to the CLI ([34c2303](https://github.com/Langspan/LangSpan.dev/commit/34c2303f85e2c528c969bb184f0162a50c26620b))
* derive sandbox reads from formal model references ([63c9dfe](https://github.com/Langspan/LangSpan.dev/commit/63c9dfeb9bf2cd4ffa0f1b1041b92ec3d758f975))
* **docs:** name the merge-back gate's current function in the landing model ([3adbf6d](https://github.com/Langspan/LangSpan.dev/commit/3adbf6dd195d614862e03823b76634d403ad3c10))
* **gate:** check wire contracts and skill size before landing ([97ca025](https://github.com/Langspan/LangSpan.dev/commit/97ca025ebbc76417075b0c4b7b0fc8333c4bad3b))
* **gate:** keep the first ratchet failure and time each step ([3dfdded](https://github.com/Langspan/LangSpan.dev/commit/3dfdded2df01da30e3ea80d38b97b7e19292d413))
* **gate:** keep the frozen-decisions target and the landing skill as they were ([186e1b6](https://github.com/Langspan/LangSpan.dev/commit/186e1b633fd23a0189c6c7495d9598c5cc47c922))
* **git:** stream commit hooks and reconcile uncertain updates ([97724b8](https://github.com/Langspan/LangSpan.dev/commit/97724b811cccacaeefe778ad60ebd07eae8b8766))
* **landing:** read exact-base full results and report quarantined tests ([6d89c03](https://github.com/Langspan/LangSpan.dev/commit/6d89c037bbcc919624840226984380e0b72c6c2f))
* **landing:** reconcile outstanding queue entries against the base ([aef867a](https://github.com/Langspan/LangSpan.dev/commit/aef867af34dce964f40e638ca5199997dc946691))
* **landing:** recover supervised submissions from transient failures ([039a591](https://github.com/Langspan/LangSpan.dev/commit/039a5917a8d05e7b23ba36d02e27952563f313f3)), closes [#1283](https://github.com/Langspan/LangSpan.dev/issues/1283)
* **landing:** report the retained merge-back gate log ([ed8f8ee](https://github.com/Langspan/LangSpan.dev/commit/ed8f8ee9caf3d64665e7b6f6d6b065066bb870b1))
* **landing:** resume interrupted promotions within their original bounds ([f6af0f7](https://github.com/Langspan/LangSpan.dev/commit/f6af0f77dfc4caab7ca6959308351cb12b7a4139))
* **landing:** retain the log and failure details for each gate run ([f4bc0ac](https://github.com/Langspan/LangSpan.dev/commit/f4bc0acf405673d12960075c310e5d0d48991fd7))
* **land:** run the fetched base policy against the candidate ([4981493](https://github.com/Langspan/LangSpan.dev/commit/498149394362652cb517ef83f59a49bca19464d6))
* **live:** restore stderr only after the terminal is dropped ([7f35da8](https://github.com/Langspan/LangSpan.dev/commit/7f35da86dec4e935de63d9c1c50bf2d1ae54d171))
* **process:** own demo and replay children in the bounded adapter ([35b6f31](https://github.com/Langspan/LangSpan.dev/commit/35b6f31e79b30f894ce4c437a913f0bb9ff5f6bf))
* **promote:** apply merge policy to requests and release notes ([5fed11c](https://github.com/Langspan/LangSpan.dev/commit/5fed11cdec83ceb09b551aa4f8ee5d60e006f115))
* **promote:** keep checked commits in default branch history ([f982f42](https://github.com/Langspan/LangSpan.dev/commit/f982f4256e14fbb39a01cbe1df4ca96b16d17429))
* **promote:** release repair holds on verified delivery ([9f86f35](https://github.com/Langspan/LangSpan.dev/commit/9f86f35183ae02993ec506f8888e2165d1db1573))
* **promote:** resume cross-platform repairs from exact hosted proof ([ae84e3c](https://github.com/Langspan/LangSpan.dev/commit/ae84e3c2df87dacf1476888f402ac51db93735fc))
* **promote:** stop on failed enrollment and GitHub reads ([43aaf9f](https://github.com/Langspan/LangSpan.dev/commit/43aaf9ffc53e617c59c0e92da738b301236e95ee))
* **ratchets:** count the terminal handoff where it now lives ([7ecc0ea](https://github.com/Langspan/LangSpan.dev/commit/7ecc0ea4c80ca29765a6013fdbe2e12d8b8831c0))
* resolve live adopter and name ended session on adopt refusal ([e16879d](https://github.com/Langspan/LangSpan.dev/commit/e16879dbd5609590be370b6b1bc7395737c751a2))
* retain promotion follower history across invocations ([d21a12b](https://github.com/Langspan/LangSpan.dev/commit/d21a12b225a0a6bbb006a9cb4a7dfe4ae0e7b05b))
* separate workflow dispatch from time to verdict ([c6d25ec](https://github.com/Langspan/LangSpan.dev/commit/c6d25ec17b8f750702a4853c4eba349817ac71bf))
* **skills:** keep the landing skill under its size limit ([98bda18](https://github.com/Langspan/LangSpan.dev/commit/98bda18bebd61e10c2224eeefab0480af92910d1))
* submit the full reviewed range from a handoff ([44b275d](https://github.com/Langspan/LangSpan.dev/commit/44b275dc92349c69605f1a4c36546dce4d030aad))
* **swarm:** complete the wire contract for returning to a swarm ([7771eaa](https://github.com/Langspan/LangSpan.dev/commit/7771eaae8ea173a48d6f7c51dd76f0fc313b29d9))
* **swarm:** record the pane before starting its host ([9ec48c0](https://github.com/Langspan/LangSpan.dev/commit/9ec48c03cfa6749442a5d1c24c1b11d19a8d0053))
* **swarm:** resolve the workspace from applicable host hooks ([84abd4e](https://github.com/Langspan/LangSpan.dev/commit/84abd4e85fd49ecd7f2d530bbd91684b84208df7))
* **swarm:** type and verify the member rebind wire contract ([ad37b73](https://github.com/Langspan/LangSpan.dev/commit/ad37b73ada7c6b927b6406e01113e6e72957a543))
* **test:** keep the orphan fixture waiting on its pipe under dash ([c095704](https://github.com/Langspan/LangSpan.dev/commit/c095704809e12cbf12470ad88b666c620a195349))
* **test:** keep the orphan fixture waiting on its pipe under dash ([14860de](https://github.com/Langspan/LangSpan.dev/commit/14860de76794e3c41fd850d3214a94401338a3a3))
* wait for browser and database fixture events ([ecf1eb3](https://github.com/Langspan/LangSpan.dev/commit/ecf1eb30b876551202852253baebf059d227c0a4))

## [0.51.0](https://github.com/Langspan/LangSpan.dev/compare/v0.50.0...v0.51.0) (2026-12-04)


### Features

* land 109 change(s) from trunk ([#1276](https://github.com/Langspan/LangSpan.dev/issues/1276)) ([6de0b87](https://github.com/Langspan/LangSpan.dev/commit/6de0b872403eb046bfdd7ad1d7f1f3aaa9364949))

## [0.50.0](https://github.com/Langspan/LangSpan.dev/compare/v0.49.1...v0.50.0) (2026-12-04)


### Features

* land 63 change(s) from trunk ([#1157](https://github.com/Langspan/LangSpan.dev/issues/1157)) ([d4244ed](https://github.com/Langspan/LangSpan.dev/commit/d4244edd51157cb1ad7b70546c04601dbe2c0d06)), closes [#978](https://github.com/Langspan/LangSpan.dev/issues/978)

## [0.49.1](https://github.com/Langspan/LangSpan.dev/compare/v0.49.0...v0.49.1) (2026-12-04)


### Bug fixes

* land 2 change(s) from trunk ([#1149](https://github.com/Langspan/LangSpan.dev/issues/1149)) ([7434690](https://github.com/Langspan/LangSpan.dev/commit/7434690eb6187bac57db04fccd1e36366912601b))

## [0.49.0](https://github.com/Langspan/LangSpan.dev/compare/v0.48.0...v0.49.0) (2026-12-04)


### Features

* integrate the internal product factory, domain skills and consumer evidence study ([#1138](https://github.com/Langspan/LangSpan.dev/issues/1138)) ([29aec59](https://github.com/Langspan/LangSpan.dev/commit/29aec59160b760bb7bd02f37b2418776788d911e))

## [0.48.0](https://github.com/Langspan/LangSpan.dev/compare/v0.47.2...v0.48.0) (2026-12-03)


### Features

* land 27 change(s) from trunk ([#1125](https://github.com/Langspan/LangSpan.dev/issues/1125)) ([4eccc5e](https://github.com/Langspan/LangSpan.dev/commit/4eccc5e7b3db9bcf7b2cef0ad418bca821e4146f))

## [0.47.2](https://github.com/Langspan/LangSpan.dev/compare/v0.47.1...v0.47.2) (2026-12-03)


### Bug fixes

* **live:** exit when the terminal closes instead of spinning ([#1101](https://github.com/Langspan/LangSpan.dev/issues/1101)) ([256cdb0](https://github.com/Langspan/LangSpan.dev/commit/256cdb0f9992037c3adf08498787082138e85036))

## [0.47.1](https://github.com/Langspan/LangSpan.dev/compare/v0.47.0...v0.47.1) (2026-12-03)


### Bug fixes

* preserve checkout timing across delayed delivery ([#1113](https://github.com/Langspan/LangSpan.dev/issues/1113)) ([e83ac81](https://github.com/Langspan/LangSpan.dev/commit/e83ac8129a5ccc137752d5ae887557a536ca09f6))

## [0.47.0](https://github.com/Langspan/LangSpan.dev/compare/v0.46.1...v0.47.0) (2026-12-03)


### Features

* land 5 change(s) from trunk ([#1106](https://github.com/Langspan/LangSpan.dev/issues/1106)) ([44eeb40](https://github.com/Langspan/LangSpan.dev/commit/44eeb40876364b726bdfa208a6fb38dd6d0a0483))

## [0.46.1](https://github.com/Langspan/LangSpan.dev/compare/v0.46.0...v0.46.1) (2026-12-03)


### Bug fixes

* **setup:** unpack ribbon colours without indexing ([#1096](https://github.com/Langspan/LangSpan.dev/issues/1096)) ([cdcf65f](https://github.com/Langspan/LangSpan.dev/commit/cdcf65fd3f426267330a57585e76773551fffcbd))

## [0.46.0](https://github.com/Langspan/LangSpan.dev/compare/v0.45.0...v0.46.0) (2026-12-03)


### Features

* **setup:** a glint across the mark when the guide opens ([#1094](https://github.com/Langspan/LangSpan.dev/issues/1094)) ([c742f68](https://github.com/Langspan/LangSpan.dev/commit/c742f68d4a10f6180ce3e1d12da60c74cf9ad0a0))

## [0.45.0](https://github.com/Langspan/LangSpan.dev/compare/v0.44.1...v0.45.0) (2026-12-03)


### Features

* **review:** show changes, tree-bound checks and unresolved concerns ([#1090](https://github.com/Langspan/LangSpan.dev/issues/1090)) ([3ace741](https://github.com/Langspan/LangSpan.dev/commit/3ace741ac5cc94de0d86ec51d88868761e58c24e))
* **setup:** end the guide by offering LangSpan Live, not the browser ([#1081](https://github.com/Langspan/LangSpan.dev/issues/1081)) ([bbaee81](https://github.com/Langspan/LangSpan.dev/commit/bbaee819c24c79cf7085c2f68d87e480b8242f9e))

## [0.44.1](https://github.com/Langspan/LangSpan.dev/compare/v0.44.0...v0.44.1) (2026-12-03)


### Bug fixes

* **bench:** hold the stand-in write until its peer meets it ([#1087](https://github.com/Langspan/LangSpan.dev/issues/1087)) ([9498551](https://github.com/Langspan/LangSpan.dev/commit/94985513e47323a7f1dbe6510edf54c42dc19447)), closes [#1085](https://github.com/Langspan/LangSpan.dev/issues/1085)

## [0.44.0](https://github.com/Langspan/LangSpan.dev/compare/v0.43.0...v0.44.0) (2026-12-03)


### Features

* **live:** a brand lockup at entry moments and a calmer working screen ([#1079](https://github.com/Langspan/LangSpan.dev/issues/1079)) ([35dddcc](https://github.com/Langspan/LangSpan.dev/commit/35dddcc5ecb9ff45485ad257d71ac2c99c27a44d))

## [0.43.0](https://github.com/Langspan/LangSpan.dev/compare/v0.42.0...v0.43.0) (2026-12-03)


### Features

* **live:** a design sweep that brings the web dashboard's views to Live ([#1077](https://github.com/Langspan/LangSpan.dev/issues/1077)) ([533b0ec](https://github.com/Langspan/LangSpan.dev/commit/533b0ec9249189dd19bb30a4d9fe2ee064976cbb))

## [0.42.0](https://github.com/Langspan/LangSpan.dev/compare/v0.41.0...v0.42.0) (2026-12-03)


### Features

* commit a hook's commands in one transaction ([#1066](https://github.com/Langspan/LangSpan.dev/issues/1066)) ([5c39643](https://github.com/Langspan/LangSpan.dev/commit/5c39643979a350325f6ae0cb4c87cdf18e333fb0))
* **live:** a Value section at parity with the dashboard's Value view ([#1070](https://github.com/Langspan/LangSpan.dev/issues/1070)) ([452e5b4](https://github.com/Langspan/LangSpan.dev/commit/452e5b43cc108656e0c6bb264d528cebc2fae5e8))

## [0.41.0](https://github.com/Langspan/LangSpan.dev/compare/v0.40.0...v0.41.0) (2026-12-03)


### Features

* land 24 change(s) from trunk ([#1068](https://github.com/Langspan/LangSpan.dev/issues/1068)) ([c2f2534](https://github.com/Langspan/LangSpan.dev/commit/c2f2534da7f43026f790ef70d2948693eab78311))

## [0.40.0](https://github.com/Langspan/LangSpan.dev/compare/v0.39.0...v0.40.0) (2026-12-03)


### Features

* land 10 change(s) from trunk ([#1062](https://github.com/Langspan/LangSpan.dev/issues/1062)) ([13222c1](https://github.com/Langspan/LangSpan.dev/commit/13222c101ee5dd3da2ecb823db7013a7d59803c2))

## [0.39.0](https://github.com/Langspan/LangSpan.dev/compare/v0.38.0...v0.39.0) (2026-12-02)


### Features

* land 26 change(s) from trunk ([#1058](https://github.com/Langspan/LangSpan.dev/issues/1058)) ([84e6399](https://github.com/Langspan/LangSpan.dev/commit/84e639983be26c83be9a9addc87e6816d1eedf3f))

## [0.38.0](https://github.com/Langspan/LangSpan.dev/compare/v0.37.0...v0.38.0) (2026-12-02)


### Features

* land 2 change(s) from trunk ([#1049](https://github.com/Langspan/LangSpan.dev/issues/1049)) ([56b67df](https://github.com/Langspan/LangSpan.dev/commit/56b67dfe20984cbd18d1969d5a4844168145021b))

## [0.37.0](https://github.com/Langspan/LangSpan.dev/compare/v0.36.0...v0.37.0) (2026-12-02)


### Features

* land 6 change(s) from trunk ([#1041](https://github.com/Langspan/LangSpan.dev/issues/1041)) ([dc00cf2](https://github.com/Langspan/LangSpan.dev/commit/dc00cf2d00551b89507dc71220e9187ad224b929))

## [0.36.0](https://github.com/Langspan/LangSpan.dev/compare/v0.35.0...v0.36.0) (2026-12-02)


### Features

* land 5 change(s) from trunk ([#1037](https://github.com/Langspan/LangSpan.dev/issues/1037)) ([dea4f1b](https://github.com/Langspan/LangSpan.dev/commit/dea4f1bb3b389fd5efdda8d16e5c43e44694657a))

## [0.35.0](https://github.com/Langspan/LangSpan.dev/compare/v0.34.0...v0.35.0) (2026-12-02)


### Features

* land 11 change(s) from trunk ([#1034](https://github.com/Langspan/LangSpan.dev/issues/1034)) ([00e6fc1](https://github.com/Langspan/LangSpan.dev/commit/00e6fc151441c7580681f12540213ef238aa90c7))

## [0.34.0](https://github.com/Langspan/LangSpan.dev/compare/v0.33.0...v0.34.0) (2026-12-02)


### Features

* land 3 change(s) from trunk ([#1031](https://github.com/Langspan/LangSpan.dev/issues/1031)) ([2ea4dea](https://github.com/Langspan/LangSpan.dev/commit/2ea4dea936ecca7b08c0f3662c81c07dce9c35e4))

## [0.33.0](https://github.com/Langspan/LangSpan.dev/compare/v0.32.1...v0.33.0) (2026-12-02)


### Features

* land 38 change(s) from trunk ([#1029](https://github.com/Langspan/LangSpan.dev/issues/1029)) ([ab0f8bc](https://github.com/Langspan/LangSpan.dev/commit/ab0f8bc07028d4e7b7ea6fe19ccbd7f0dad22372))

## [0.32.1](https://github.com/Langspan/LangSpan.dev/compare/v0.32.0...v0.32.1) (2026-12-01)


### Bug fixes

* land 14 change(s) from trunk ([#1025](https://github.com/Langspan/LangSpan.dev/issues/1025)) ([4dee7d1](https://github.com/Langspan/LangSpan.dev/commit/4dee7d1c6b87a0823a0ecc6959225fe8bbf6b774))

## [0.32.0](https://github.com/Langspan/LangSpan.dev/compare/v0.31.6...v0.32.0) (2026-12-01)


### Features

* land 7 change(s) from trunk ([#1020](https://github.com/Langspan/LangSpan.dev/issues/1020)) ([3336706](https://github.com/Langspan/LangSpan.dev/commit/33367061df6169d53fa2a99772d3ea40b18e7730))

## [0.31.6](https://github.com/Langspan/LangSpan.dev/compare/v0.31.5...v0.31.6) (2026-12-01)


### Bug fixes

* land 1 change(s) from trunk ([#1016](https://github.com/Langspan/LangSpan.dev/issues/1016)) ([0cbd288](https://github.com/Langspan/LangSpan.dev/commit/0cbd288bffedb573e6484880940dd0603da7961f))

## [0.31.5](https://github.com/Langspan/LangSpan.dev/compare/v0.31.4...v0.31.5) (2026-12-01)


### Bug fixes

* land 2 change(s) from trunk ([#1010](https://github.com/Langspan/LangSpan.dev/issues/1010)) ([9e38954](https://github.com/Langspan/LangSpan.dev/commit/9e389549ba554d7d730dcfee1e1c24295b954bf8))

## [0.31.4](https://github.com/Langspan/LangSpan.dev/compare/v0.31.3...v0.31.4) (2026-12-01)


### Bug fixes

* land 12 change(s) from trunk ([#1008](https://github.com/Langspan/LangSpan.dev/issues/1008)) ([38aa83a](https://github.com/Langspan/LangSpan.dev/commit/38aa83aec561085da279978c246f0d7182978312))

## [0.31.3](https://github.com/Langspan/LangSpan.dev/compare/v0.31.2...v0.31.3) (2026-12-01)


### Bug fixes

* land 5 change(s) from trunk ([#1004](https://github.com/Langspan/LangSpan.dev/issues/1004)) ([32a457c](https://github.com/Langspan/LangSpan.dev/commit/32a457c587d3eff6d9b7af370aa6dd0f7423c45f))

## [0.31.2](https://github.com/Langspan/LangSpan.dev/compare/v0.31.1...v0.31.2) (2026-12-01)


### Bug fixes

* land 5 change(s) from trunk ([#1002](https://github.com/Langspan/LangSpan.dev/issues/1002)) ([edd1899](https://github.com/Langspan/LangSpan.dev/commit/edd1899beee006e4fd26b2c79129ca1b2b1562d6))

## [0.31.1](https://github.com/Langspan/LangSpan.dev/compare/v0.31.0...v0.31.1) (2026-12-01)


### Bug fixes

* land 13 change(s) from trunk ([#998](https://github.com/Langspan/LangSpan.dev/issues/998)) ([9c725f2](https://github.com/Langspan/LangSpan.dev/commit/9c725f2190f1f973706962f3a3cf2c81a698b224))

## [0.31.0](https://github.com/Langspan/LangSpan.dev/compare/v0.30.0...v0.31.0) (2026-12-01)


### Features

* land 17 change(s) from trunk ([#994](https://github.com/Langspan/LangSpan.dev/issues/994)) ([8926ba7](https://github.com/Langspan/LangSpan.dev/commit/8926ba78af2ed7d82d245e306f8c29f9a658c418))

## [0.30.0](https://github.com/Langspan/LangSpan.dev/compare/v0.29.2...v0.30.0) (2026-12-01)


### Features

* land 6 change(s) from trunk ([#989](https://github.com/Langspan/LangSpan.dev/issues/989)) ([333bb48](https://github.com/Langspan/LangSpan.dev/commit/333bb481c9ecb30ca25ee3f1a172d320f7251273))

## [0.29.2](https://github.com/Langspan/LangSpan.dev/compare/v0.29.1...v0.29.2) (2026-12-01)


### Bug fixes

* land 4 change(s) from trunk ([#987](https://github.com/Langspan/LangSpan.dev/issues/987)) ([0afc2b4](https://github.com/Langspan/LangSpan.dev/commit/0afc2b4415485659e302d5a80d8f077798ffd6d2))

## [0.29.1](https://github.com/Langspan/LangSpan.dev/compare/v0.29.0...v0.29.1) (2026-12-01)


### Bug fixes

* land 1 change(s) from trunk ([#984](https://github.com/Langspan/LangSpan.dev/issues/984)) ([8863991](https://github.com/Langspan/LangSpan.dev/commit/8863991647c7934f8362088fd9f1a249f9859950))

## [0.29.0](https://github.com/Langspan/LangSpan.dev/compare/v0.28.0...v0.29.0) (2026-12-01)


### Features

* dispatch an issue through the selected Codex host ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))


### Bug fixes

* a landing waiting for the push turn keeps its place when one poll times out ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))
* catch-up's deadline is 600 s and --timeout-s sets it ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))
* hold a write by called name only for a change its session wasn't told ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))
* keep passive Codex hook sightings quiet before session registration ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))
* promote --merge counts only the checks the default branch requires ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))
* the landing gate refuses only failures the base doesn't have ([671c672](https://github.com/Langspan/LangSpan.dev/commit/671c672fed43af0e2eefa8eb4920c4c14fb34624))

## [0.28.0](https://github.com/Langspan/LangSpan.dev/compare/v0.27.0...v0.28.0) (2026-11-30)


### Features

* **bench:** a Codex driver agent for the arms without LangSpan ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))
* **bench:** every dependent told before its first write in the K1 rerun ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))
* catch-up --upstream-wins settles a conflict with the branch's own commits ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))
* hold a write that calls a changed name its session was not told of ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))
* langspan promote opens from a snapshot branch, with a conventional title ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))


### Bug fixes

* the landing gate can keep its build output between landings ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))
* the landing gate lints the workflows with actionlint ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))
* **windows:** commit --mine hands git apply its patch path without the verbatim prefix ([d73124f](https://github.com/Langspan/LangSpan.dev/commit/d73124f1825eb039c7460a36324144800ba9d232))

## [0.27.0](https://github.com/Langspan/LangSpan.dev/compare/v0.26.0...v0.27.0) (2026-11-30)


### Features

* **bench:** a backlog family, 8 or 10 sessions drawing from one queue in one checkout ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))
* **bench:** count dependents told before their first write after a change ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))
* **bench:** measure interface notice latency to a dependent's hold ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))
* graph answers after a restart do not claim current content until the startup scan has run ([9e4c4b7](https://github.com/Langspan/LangSpan.dev/commit/9e4c4b792f4442d0f322a830bd3b47acac109f2f))
* land 1 change(s) from trunk ([#922](https://github.com/Langspan/LangSpan.dev/issues/922)) ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))
* land 12 change(s) from trunk ([#937](https://github.com/Langspan/LangSpan.dev/issues/937)) ([6fd18c9](https://github.com/Langspan/LangSpan.dev/commit/6fd18c916973e9cd41012435abb45676a69de7cf))
* land 5 change(s) from trunk ([#939](https://github.com/Langspan/LangSpan.dev/issues/939)) ([9e4c4b7](https://github.com/Langspan/LangSpan.dev/commit/9e4c4b792f4442d0f322a830bd3b47acac109f2f))
* land 7 change(s) from trunk ([#927](https://github.com/Langspan/LangSpan.dev/issues/927)) ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))
* langspan dispatch keeps N agents working through a queue of issues ([6fd18c9](https://github.com/Langspan/LangSpan.dev/commit/6fd18c916973e9cd41012435abb45676a69de7cf))
* open collisions in the recap and on the dashboard ([9e4c4b7](https://github.com/Langspan/LangSpan.dev/commit/9e4c4b792f4442d0f322a830bd3b47acac109f2f))
* render the README's benchmark figures from the claims file ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))


### Bug fixes

* size the io-timeout subscriber test by the kernel's socket buffer ([1613c33](https://github.com/Langspan/LangSpan.dev/commit/1613c33350276107ef3d15c481205cf2e1405bff))
* **windows:** no verbatim \\?\ path reaches Git ([9e4c4b7](https://github.com/Langspan/LangSpan.dev/commit/9e4c4b792f4442d0f322a830bd3b47acac109f2f))
* **windows:** the local time zone comes from the system's settings on Windows ([9e4c4b7](https://github.com/Langspan/LangSpan.dev/commit/9e4c4b792f4442d0f322a830bd3b47acac109f2f))

## [0.26.0](https://github.com/Langspan/LangSpan.dev/compare/v0.25.0...v0.26.0) (2026-11-30)


### Features

* hold every README figure to its benchmark record ([06f6c04](https://github.com/Langspan/LangSpan.dev/commit/06f6c040b7d7e2e4175c6f03502e5b6e84379cd3))
* hold the README figures to the retained evidence ([06f6c04](https://github.com/Langspan/LangSpan.dev/commit/06f6c040b7d7e2e4175c6f03502e5b6e84379cd3))
* land 12 change(s) from trunk ([#916](https://github.com/Langspan/LangSpan.dev/issues/916)) ([f6ba33c](https://github.com/Langspan/LangSpan.dev/commit/f6ba33ce17d701ae420c59d3ae1ed3eecd0b87ca))
* land 3 change(s) from trunk ([#919](https://github.com/Langspan/LangSpan.dev/issues/919)) ([06f6c04](https://github.com/Langspan/LangSpan.dev/commit/06f6c040b7d7e2e4175c6f03502e5b6e84379cd3))
* langspan collision resolve marks an open collision resolved, naming who did ([5b757b1](https://github.com/Langspan/LangSpan.dev/commit/5b757b18eb48210da7f998aa885e35bf0d523635))
* langspan land gates every waiting landing in one run, bisecting a failure ([06f6c04](https://github.com/Langspan/LangSpan.dev/commit/06f6c040b7d7e2e4175c6f03502e5b6e84379cd3))


### Bug fixes

* **bench:** score a backlog run per push, counting every commit a push landed ([f6ba33c](https://github.com/Langspan/LangSpan.dev/commit/f6ba33ce17d701ae420c59d3ae1ed3eecd0b87ca))

## [0.25.0](https://github.com/Langspan/LangSpan.dev/compare/v0.24.0...v0.25.0) (2026-11-30)


### Features

* **bench:** score a long backlog run from the integration remote: verified commits per hour and breakages that reached main ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* land 9 change(s) from trunk ([#910](https://github.com/Langspan/LangSpan.dev/issues/910)) ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* **mcp:** record and list standing decisions with langspan_decide and langspan_decisions ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* **windows:** Git, shell observation and commit --mine run on Windows ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* **windows:** hooks install, hold marks are kept and the access token draws randomness on Windows ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))


### Bug fixes

* a newer notice for a file keeps the dependents of the one it replaces ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* langspan decisions shows each decision's age, not a boot-clock count ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* **windows:** file keys are /-separated on every platform ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))
* **windows:** file keys are /-separated on every platform ([71815ad](https://github.com/Langspan/LangSpan.dev/commit/71815adc8aac0fe50c4711b65ce82915ee4961cc))

## [0.24.0](https://github.com/Langspan/LangSpan.dev/compare/v0.23.0...v0.24.0) (2026-11-30)


### Features

* a session in another worktree is briefed of an interface change once it reads a listed dependent ([227f735](https://github.com/Langspan/LangSpan.dev/commit/227f735723afe4b62e0a5715444abe7aa117d363))
* hold a write to a file a changed interface lists until its session is told ([227f735](https://github.com/Langspan/LangSpan.dev/commit/227f735723afe4b62e0a5715444abe7aa117d363))
* land 10 change(s) from trunk ([#900](https://github.com/Langspan/LangSpan.dev/issues/900)) ([227f735](https://github.com/Langspan/LangSpan.dev/commit/227f735723afe4b62e0a5715444abe7aa117d363))


### Bug fixes

* skip another tool's version in the status-page release-marker check ([227f735](https://github.com/Langspan/LangSpan.dev/commit/227f735723afe4b62e0a5715444abe7aa117d363))

## [0.23.0](https://github.com/Langspan/LangSpan.dev/compare/v0.22.0...v0.23.0) (2026-11-30)


### Features

* **bench:** split the shared-checkout context cost into skill and briefing parts ([f538372](https://github.com/Langspan/LangSpan.dev/commit/f538372382b15d14c3d2f6dac2886a57d40673ad))
* hold once a write that reverses a standing decision ([f538372](https://github.com/Langspan/LangSpan.dev/commit/f538372382b15d14c3d2f6dac2886a57d40673ad))
* land 9 change(s) from trunk ([#873](https://github.com/Langspan/LangSpan.dev/issues/873)) ([f538372](https://github.com/Langspan/LangSpan.dev/commit/f538372382b15d14c3d2f6dac2886a57d40673ad))


### Bug fixes

* the decision hold logs nothing in a workspace without decisions ([f538372](https://github.com/Langspan/LangSpan.dev/commit/f538372382b15d14c3d2f6dac2886a57d40673ad))

## [0.22.0](https://github.com/Langspan/LangSpan.dev/compare/v0.21.0...v0.22.0) (2026-11-30)


### Features

* a landing that does not combine is a collision until the same session lands ([66c0609](https://github.com/Langspan/LangSpan.dev/commit/66c0609cff5cd24a00c1d13085fd1f405c2313b6))
* a retained real Claude Code run gives the rework benchmark file ([ac0d6b5](https://github.com/Langspan/LangSpan.dev/commit/ac0d6b5dc95a19ac456eee1e226504ecd7bce639))
* **hook:** name a peer's recent lines a shell command replaced, and read a line after a heredoc ([ac0d6b5](https://github.com/Langspan/LangSpan.dev/commit/ac0d6b5dc95a19ac456eee1e226504ecd7bce639))
* land 10 change(s) from trunk ([#859](https://github.com/Langspan/LangSpan.dev/issues/859)) ([63ef593](https://github.com/Langspan/LangSpan.dev/commit/63ef5932193256c78e14ffee0a3fd29ec78fa6e5))
* land 14 change(s) from trunk ([#866](https://github.com/Langspan/LangSpan.dev/issues/866)) ([ac0d6b5](https://github.com/Langspan/LangSpan.dev/commit/ac0d6b5dc95a19ac456eee1e226504ecd7bce639))
* land 22 change(s) from trunk ([#849](https://github.com/Langspan/LangSpan.dev/issues/849)) ([66c0609](https://github.com/Langspan/LangSpan.dev/commit/66c0609cff5cd24a00c1d13085fd1f405c2313b6))
* langspan_collisions MCP tool lists the collisions still to reconcile ([66c0609](https://github.com/Langspan/LangSpan.dev/commit/66c0609cff5cd24a00c1d13085fd1f405c2313b6))
* the K1 benchmark records refusal outcomes and rework tokens per outcome ([63ef593](https://github.com/Langspan/LangSpan.dev/commit/63ef5932193256c78e14ffee0a3fd29ec78fa6e5))
* the Live view draws a message from one session reaching another ([66c0609](https://github.com/Langspan/LangSpan.dev/commit/66c0609cff5cd24a00c1d13085fd1f405c2313b6))
* the Value view shows queued landings and how long each waited ([63ef593](https://github.com/Langspan/LangSpan.dev/commit/63ef5932193256c78e14ffee0a3fd29ec78fa6e5))
* **wake:** start Claude Code headless in a worktree of its own for an owner message nobody took ([63ef593](https://github.com/Langspan/LangSpan.dev/commit/63ef5932193256c78e14ffee0a3fd29ec78fa6e5))
* **wake:** the owner's wake setting, the rule that says a wake is due, and the woken session's message ([63ef593](https://github.com/Langspan/LangSpan.dev/commit/63ef5932193256c78e14ffee0a3fd29ec78fa6e5))
* **windows:** the line journal, the observation spool and wait marks keep their files on Windows ([ac0d6b5](https://github.com/Langspan/LangSpan.dev/commit/ac0d6b5dc95a19ac456eee1e226504ecd7bce639))


### Bug fixes

* a release's fixtures push never recreates a merged release branch ([63ef593](https://github.com/Langspan/LangSpan.dev/commit/63ef5932193256c78e14ffee0a3fd29ec78fa6e5))
* the benchmark stand-in reads the changed signature from the checkout in the shared arms instead of waiting for a notice ([ac0d6b5](https://github.com/Langspan/LangSpan.dev/commit/ac0d6b5dc95a19ac456eee1e226504ecd7bce639))
* the queued-landing test reads each message's recipient from the message ([66c0609](https://github.com/Langspan/LangSpan.dev/commit/66c0609cff5cd24a00c1d13085fd1f405c2313b6))

## [0.21.0](https://github.com/Langspan/LangSpan.dev/compare/v0.20.0...v0.21.0) (2026-11-30)


### Features

* a landing held while the line is red is queued and runs when a promotion passes ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* chained_events gives each event on a page and in a subscription frame its link in the chain ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* index Swift source (.swift) ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* land 7 change(s) from trunk ([#833](https://github.com/Langspan/LangSpan.dev/issues/833)) ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* serve a held rename's names in /api/events and classify the Rename held scene ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* **windows:** a file's identity and link count through langspan-windows ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* **windows:** the coordinator and its clients over the named pipe ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))


### Bug fixes

* EventLink lives beside Request and Response in the TypeScript client ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* EventLink lives beside Request and Response in the TypeScript client ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* LangSpan's own clients do not name chained_events, so their event pages stay full ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* the landing gate test knows windows.yml's workspace build and named-pipe test ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))
* the TypeScript client types a page entry's chain fields as EventLink, beside RecordedEvent ([c54973c](https://github.com/Langspan/LangSpan.dev/commit/c54973c9e4ab1e858a88e8e36b12812466e3be77))

## [0.20.0](https://github.com/Langspan/LangSpan.dev/compare/v0.19.0...v0.20.0) (2026-11-29)


### Features

* land 23 change(s) from trunk ([#827](https://github.com/Langspan/LangSpan.dev/issues/827)) ([1541da2](https://github.com/Langspan/LangSpan.dev/commit/1541da2f9c357283473e3274f136dde4c22882f3))
* record a held rename as a rename_held refusal with its old and new names ([1541da2](https://github.com/Langspan/LangSpan.dev/commit/1541da2f9c357283473e3274f136dde4c22882f3))
* the benchmark results document gives tokens per accepted task and time to a correct result ([1541da2](https://github.com/Langspan/LangSpan.dev/commit/1541da2f9c357283473e3274f136dde4c22882f3))


### Bug fixes

* a start or prompt hook counts its turn before its slow steps, so a loaded dry run measures every turn it can ([1541da2](https://github.com/Langspan/LangSpan.dev/commit/1541da2f9c357283473e3274f136dde4c22882f3))
* add the 0.19.0 release fixtures (golden stores, event-type and wire-field lists, RELEASES row) ([1541da2](https://github.com/Langspan/LangSpan.dev/commit/1541da2f9c357283473e3274f136dde4c22882f3))

## [0.19.0](https://github.com/Langspan/LangSpan.dev/compare/v0.18.2...v0.19.0) (2026-11-29)


### Features

* land 6 change(s) from trunk ([#800](https://github.com/Langspan/LangSpan.dev/issues/800)) ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* serve a landing in the dashboard event feed and replay it as a Landed scene ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))


### Bug fixes

* golden stores and frozen event-type list of v0.17.0 ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* golden stores and frozen event-type list of v0.18.0 ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* golden stores and frozen event-type list of v0.18.1 on trunk ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* golden stores and frozen event-type list of v0.18.2 on trunk ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* golden stores and frozen event-type lists of v0.16.2, v0.17.0 and v0.18.0 ([#818](https://github.com/Langspan/LangSpan.dev/issues/818)) ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* **release:** publish the real version to npm on every release ([#812](https://github.com/Langspan/LangSpan.dev/issues/812)) ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* **release:** the release pull request carries its own fixtures ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))
* the threat model names the npm release job ([ac6bd02](https://github.com/Langspan/LangSpan.dev/commit/ac6bd023e57effa91696aa4291f30a9956d15628))

## [0.18.2](https://github.com/Langspan/LangSpan.dev/compare/v0.18.1...v0.18.2) (2026-11-29)


### Bug fixes

* golden stores and frozen event-type lists of v0.16.2, v0.17.0 and v0.18.0 ([#818](https://github.com/Langspan/LangSpan.dev/issues/818)) ([0b5c049](https://github.com/Langspan/LangSpan.dev/commit/0b5c049ce004d7d2a9290b161532ed227ea988ef))

## [0.18.1](https://github.com/Langspan/LangSpan.dev/compare/v0.18.0...v0.18.1) (2026-11-29)


### Bug fixes

* **release:** publish the real version to npm on every release ([#812](https://github.com/Langspan/LangSpan.dev/issues/812)) ([b1f3e17](https://github.com/Langspan/LangSpan.dev/commit/b1f3e1740bbd90e8346fc1bd5822d51f90bd2df3))

## [0.18.0](https://github.com/Langspan/LangSpan.dev/compare/v0.17.0...v0.18.0) (2026-11-29)


### Features

* index Kotlin source and scripts (.kt, .kts) ([0217e14](https://github.com/Langspan/LangSpan.dev/commit/0217e14f69907ddb2eb83b893db651ba8799f626))


### Bug fixes

* **hook:** refuse a wait whose file can no longer be read ([0217e14](https://github.com/Langspan/LangSpan.dev/commit/0217e14f69907ddb2eb83b893db651ba8799f626))

## [0.17.0](https://github.com/Langspan/LangSpan.dev/compare/v0.16.2...v0.17.0) (2026-11-29)


### Features

* index C++ source and headers (.cpp, .hpp and the rest) ([2b840b1](https://github.com/Langspan/LangSpan.dev/commit/2b840b1a01a655d8421328724c44111fee5582ed))
* index PHP source (.php) ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* langspan conformance run replays the protocol's vectors against any coordinator ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* langspan message --now, answered as pushed or with the reason it was not ([41c30f0](https://github.com/Langspan/LangSpan.dev/commit/41c30f070113765856e7859da142676f7e005c2d))
* Moments tour and Scoreboard on the dashboard page ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* publish each release to the Homebrew tap ([41c30f0](https://github.com/Langspan/LangSpan.dev/commit/41c30f070113765856e7859da142676f7e005c2d))
* publish langspan and @langspan/client to npm ([2b840b1](https://github.com/Langspan/LangSpan.dev/commit/2b840b1a01a655d8421328724c44111fee5582ed))
* push a --now message into the recipient's Claude Code session through its langspan mcp process ([41c30f0](https://github.com/Langspan/LangSpan.dev/commit/41c30f070113765856e7859da142676f7e005c2d))
* record, list and forget standing decisions ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* tell a session when its issue's area is at the work-in-progress limit ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* **windows:** exec-bit checks through one helper, and the Windows owner-only rule in the threat model ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* **windows:** owner-only state files and directories in the langspan crate through langspan-windows ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* **windows:** process control through job objects in the langspan crate ([2b840b1](https://github.com/Langspan/LangSpan.dev/commit/2b840b1a01a655d8421328724c44111fee5582ed))
* **windows:** terminate_process ends one of the user's processes, in langspan-windows ([2b840b1](https://github.com/Langspan/LangSpan.dev/commit/2b840b1a01a655d8421328724c44111fee5582ed))


### Bug fixes

* a refused push-turn or reservation event leaves the state unchanged ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* keep the push-turn refusal fix within the size ratchet ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* the stand-in ends only once its peers show edits in every mode, so a dry run is never briefed too late ([41c30f0](https://github.com/Langspan/LangSpan.dev/commit/41c30f070113765856e7859da142676f7e005c2d))
* trunk's owner-only and demo-quote tests on macOS and the new quickstart ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))
* untrack the absolute node_modules symlink and date v0.16.0 29 November ([#771](https://github.com/Langspan/LangSpan.dev/issues/771)) ([d71e37c](https://github.com/Langspan/LangSpan.dev/commit/d71e37c6928c9affd2d4f16751e8ccc58337e290))

## [0.16.2](https://github.com/Langspan/LangSpan.dev/compare/v0.16.1...v0.16.2) (2026-11-29)


### Bug fixes

* untrack the absolute node_modules symlink and date v0.16.0 29 November ([#771](https://github.com/Langspan/LangSpan.dev/issues/771)) ([e208f1f](https://github.com/Langspan/LangSpan.dev/commit/e208f1ff2a7e62f469488543758a4984e3569a64))

## [0.16.1](https://github.com/Langspan/LangSpan.dev/compare/v0.16.0...v0.16.1) (2026-11-29)


### Bug fixes

* **release:** release-please opens the release pull request again ([#749](https://github.com/Langspan/LangSpan.dev/issues/749)) ([dd7a4c5](https://github.com/Langspan/LangSpan.dev/commit/dd7a4c5d24bf776e5d6bb45cb83a5da680a8d4b2)), closes [#85](https://github.com/Langspan/LangSpan.dev/issues/85)

## [0.16.0](https://github.com/Langspan/LangSpan.dev/compare/v0.15.1...v0.16.0) (2026-11-29)


### Features

* /api/value serves the waiting work, DORA days and bands, and the WSJF ranking ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* a CLA check: each pull request's authors sign CLA.md once by commenting on it ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* a landing renews its push turn while the gate runs, so a killed one holds it up for at most 60 s ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a langspan-windows crate with the sleep-inclusive Windows clock ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a message from an agent's shell takes its sender from the running session ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a peer's briefing line names a session that stopped on a limit ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a stop on a rate limit records session_limited and marks the session limited ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* admit a for loop over literal words as each pass's literal form ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* classify Git conflicts, remote rejections and reverts in a finished shell command ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* Claude Code task skills for landing, recovery and shared commits ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* decide in the core what a standing decision holds and which of its lines a write reverses ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* derive a queue of collided work from refusals (first slice of B19) ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* expected-version checks over MCP, langspan_admit expected and langspan_complete written ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* job objects and a process probe on Windows, in langspan-windows ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* keep worked examples as events: example_recorded, example_shown, example_retired ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan catch-up keeps a shared checkout current without disturbing live edits ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* langspan collisions lists the refusals still to reconcile (second slice of B19) ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* langspan example list and retire, the langspan_examples MCP tool, and show_example ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan git-trouble, weekly Git counts beside the trouble agents' shells met ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan land closes the issues its landed commits fix ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan land COMMIT... lands a session's commits under the repository's gate ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* langspan land with no commits lands the session's own unlanded ones ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan message --to-path tells the sessions concerned with a file, decided at each briefing ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan message --to-symbol tells the sessions working on files that define or mention a name ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* langspan promote keeps one pull request from the integration branch to the default branch ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* langspan refactor add-parameter, a new last parameter and a default argument in every call ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan refactor move and the MCP operation move ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan refactor recipe, a named list of refactor steps in the state directory ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan_doctor MCP tool, its integration and real-host tests, and the docs ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan_doctor reads the setup findings over MCP, and no MCP tool changes host configuration ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* langspan_refactor, the MCP tool for refactor rename ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* name the contracts an intent changes or reads and tell the sessions that meet on one ([873d1da](https://github.com/Langspan/LangSpan.dev/commit/873d1dafa0356e12caf1f4db353d96849772d7cd))
* offer a worked example after the code briefing at the prompt hook ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* owner-only files and directories on Windows, in langspan-windows ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* plan refactor move, one definition to a sibling Rust or Go file ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* plan_work, the rules that split planned work units into independent groups ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* read a Claude Code stop's transcript for its token counts when usage is on ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* read model and token counts from the new lines of a Claude Code transcript ([873d1da](https://github.com/Langspan/LangSpan.dev/commit/873d1dafa0356e12caf1f4db353d96849772d7cd))
* recap and today list a session that stopped on a limit, with a real-daemon test of the stop and the peer's briefing ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* record a worked example beside a passing check of the tree after a session's last write ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* record each Claude Code turn's token counts at its stop and show them with langspan usage ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* record Git trouble as git_trouble_observed, capability git_trouble ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* send_message takes to_paths over MCP, with a test that a message to files refuses a named session ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* tell both sessions in their next briefing that their intents meet on a named contract ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the collisions CLI text and a real-daemon test (second slice of B19) ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* the collisions store read, its text, fixtures and docs (second slice of B19) ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* the coordinator's owner-only named pipe on Windows, in langspan-windows ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* the K1 benchmark's duplicate-pickup and same-file-edit families ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the Moments and Scoreboard model, scene classification and counts that name their source ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the owner's design pass for the Live dashboard ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the owner's design pass for the Value dashboard ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the recap shows each session's recorded tokens and model ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* the send result of a message to files or a name lists the sessions concerned now ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* the side-by-side replay's model, worktrees only against LangSpan, from two benchmark run records ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the TypeScript client types record_usage, usage and their outcomes ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the Value data counts each release's features and fixes, the work waiting for one, and the WSJF backlog ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* the Value page leads with value delivered, then DORA's four keys, work mix, the WSJF backlog and coordination ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* the Value page reports landed work against the repository's work-mix policy ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* the Value page shows the mix of landed work by commit type over 24 hours and 7 days ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the Value page's model, styles, tests and browser check for value delivered, DORA's keys, work mix and the WSJF backlog ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* typed intents: a rename, signature change, removal or move of a symbol is told to the session whose plan or files meet it ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* typed intents: the wire, the command-line options and the MCP parts, with their docs ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))


### Bug fixes

* a call delivered again after a wait's refusal gets that refusal, not a historical conflict ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a peer's delivery key changes only when the peer is limited ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a registration takes over a workspace ID whose root is gone, for the same repository ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* a status too large for one frame is read from its records ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* catch-up's JSON adds told and not_told without index expressions ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* close the collisions test in tests/line_ownership.rs ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* drop another test's doc comment that came along with the expected-version test ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* every text file is LF in a Windows checkout, so the core tests that read docs pass there ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* langspan land gates on CI's full lane and prints the gate's first error ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* no needless borrows in the landing printer moved out of fn integrate ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* pin the hook's replies to the Claude Code 2.1.332 shell events (trunk CI) ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* place a Hermes session by its profile's state.db directory, not the gateway's cwd ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* put AdmitTool back on its own line in the command enum ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* remove the node_modules symlink committed to trunk, and ignore one ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* say where hooks were turned away: doctor, the Value page and the docs ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the benchmark runs on a dogfooding sign-in folder by keeping its user level out of every session ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the contract lines keep the core's import rules ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the kept refusal is read without index expressions ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the landing gate gives a failed test the two retries CI's full lane does ([3258284](https://github.com/Langspan/LangSpan.dev/commit/3258284a7ee7e7d4cd07c00f8f576e592868f13e))
* the pre-tool hook keeps and replays a wait's refusal through the helpers ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the shell reader pairs single quotes in a double-quoted ${…} as Bash does, and reads commits in substitutions ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the task skills follow setup --verbose and uninstall as the general skill does ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the TypeScript client's LiveTrouble comment opens with /** ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the TypeScript client's usage commands take null where the wire does ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the usage and git-trouble responses ignore a field they do not know ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))
* the Value page names a ranked issue by its number, with no link, as the page holds no address beyond its own origin ([b616062](https://github.com/Langspan/LangSpan.dev/commit/b616062d945ca6a6229db4ee00b8d8ed1be2d9ae))
* type admit_expected in the TypeScript client and put AdmitTool back on its own line in the wire twin ([ac0554d](https://github.com/Langspan/LangSpan.dev/commit/ac0554d0d00c16aba7f08599357984985130d22b))
* type record_git_trouble's kind and verb by name, as the TypeScript client reads them ([7d5dae0](https://github.com/Langspan/LangSpan.dev/commit/7d5dae091915a21d06a2d16c0d01f2840a528543))

## [0.15.1](https://github.com/Langspan/LangSpan.dev/compare/v0.15.0...v0.15.1) (2026-11-29)


### Bug fixes

* commit --mine commits the session's hunks and reports the rest ([#688](https://github.com/Langspan/LangSpan.dev/issues/688)) ([#695](https://github.com/Langspan/LangSpan.dev/issues/695)) ([bf663f7](https://github.com/Langspan/LangSpan.dev/commit/bf663f74e4c089b4c3e864be0a24fa7a6d1c7216))

## [0.15.0](https://github.com/Langspan/LangSpan.dev/compare/v0.14.0...v0.15.0) (2026-11-28)


### Features

* a TypeScript client for the coordination protocol ([#632](https://github.com/Langspan/LangSpan.dev/issues/632)) ([#676](https://github.com/Langspan/LangSpan.dev/issues/676)) ([58c14ab](https://github.com/Langspan/LangSpan.dev/commit/58c14ab2ea6ce1868eb1abaf178f454566764582))
* replay the event log and show its head digest ([#91](https://github.com/Langspan/LangSpan.dev/issues/91)) ([#667](https://github.com/Langspan/LangSpan.dev/issues/667)) ([1e39623](https://github.com/Langspan/LangSpan.dev/commit/1e396238f5f632e511be59bc77c645618d334be2))


### Bug fixes

* commit --mine takes files a session's own commands generated ([#685](https://github.com/Langspan/LangSpan.dev/issues/685)) ([#692](https://github.com/Langspan/LangSpan.dev/issues/692)) ([5b1fd7c](https://github.com/Langspan/LangSpan.dev/commit/5b1fd7c1c452d7e83c03a6d3bedde0a02eb0e8a8))


### Performance

* shorter briefings in a shared checkout ([#674](https://github.com/Langspan/LangSpan.dev/issues/674)) ([#696](https://github.com/Langspan/LangSpan.dev/issues/696)) ([fc99c10](https://github.com/Langspan/LangSpan.dev/commit/fc99c10eb6386f828a9698f6a062be99df3c136b))

## [0.14.0](https://github.com/Langspan/LangSpan.dev/compare/v0.13.0...v0.14.0) (2026-11-28)


### Features

* **dashboard:** /api/value from the coordinator log, Git and transcripts ([#669](https://github.com/Langspan/LangSpan.dev/issues/669)) ([#675](https://github.com/Langspan/LangSpan.dev/issues/675)) ([41fc5fd](https://github.com/Langspan/LangSpan.dev/commit/41fc5fd5549b3854949fb56fe2cdc75d5fd84d2e))
* **dashboard:** two views, Live and Value; a card's file facts in its popover ([#668](https://github.com/Langspan/LangSpan.dev/issues/668)) ([#673](https://github.com/Langspan/LangSpan.dev/issues/673)) ([b2342a0](https://github.com/Langspan/LangSpan.dev/commit/b2342a0c569ffcfe70d4e568b9d2b16b6e7e4c4d))

## [0.13.0](https://github.com/Langspan/LangSpan.dev/compare/v0.12.0...v0.13.0) (2026-11-28)


### Features

* versioned keys with typed changes ([#629](https://github.com/Langspan/LangSpan.dev/issues/629)) ([#664](https://github.com/Langspan/LangSpan.dev/issues/664)) ([984f542](https://github.com/Langspan/LangSpan.dev/commit/984f5427eff5f43660d75fb259023cf3d4d4ad15))


### Performance

* line ranges in briefings and a leaner skill ([#655](https://github.com/Langspan/LangSpan.dev/issues/655)) ([#660](https://github.com/Langspan/LangSpan.dev/issues/660)) ([64e6fc2](https://github.com/Langspan/LangSpan.dev/commit/64e6fc25c5f2e94e052cfb4cfe99fbecc16b5298))

## [0.12.0](https://github.com/Langspan/LangSpan.dev/compare/v0.11.0...v0.12.0) (2026-11-28)


### Features

* a hash-chained event log with replay and verify ([#91](https://github.com/Langspan/LangSpan.dev/issues/91)) ([#649](https://github.com/Langspan/LangSpan.dev/issues/649)) ([c539547](https://github.com/Langspan/LangSpan.dev/commit/c539547f5b95911bef824a49b110f6976730c264))
* tell a session when main moves under its work ([#558](https://github.com/Langspan/LangSpan.dev/issues/558)) ([#618](https://github.com/Langspan/LangSpan.dev/issues/618)) ([9930ad4](https://github.com/Langspan/LangSpan.dev/commit/9930ad469ad8d1534421842a27ed69f73426e6d9))


### Bug fixes

* the status page names 0.11.0, and each release PR bumps it ([#644](https://github.com/Langspan/LangSpan.dev/issues/644)) ([#654](https://github.com/Langspan/LangSpan.dev/issues/654)) ([72b96a3](https://github.com/Langspan/LangSpan.dev/commit/72b96a3cad95c90b3fd6961b9a15a104f29907c1))


### Performance

* cut the context LangSpan adds to each session ([#624](https://github.com/Langspan/LangSpan.dev/issues/624)) ([#650](https://github.com/Langspan/LangSpan.dev/issues/650)) ([94e3704](https://github.com/Langspan/LangSpan.dev/commit/94e37041b238ecea3ec9b414b907d693349e7086))
* give the LangSpan arm its skill as system prompt text, not the Skill tool ([#624](https://github.com/Langspan/LangSpan.dev/issues/624)) ([#634](https://github.com/Langspan/LangSpan.dev/issues/634)) ([1289a43](https://github.com/Langspan/LangSpan.dev/commit/1289a43fcadca43ccee3ca16f9081bad75775424))

## [0.11.0](https://github.com/Langspan/LangSpan.dev/compare/v0.10.0...v0.11.0) (2026-11-28)


### Features

* a push-contention benchmark family ([#611](https://github.com/Langspan/LangSpan.dev/issues/611)) ([#615](https://github.com/Langspan/LangSpan.dev/issues/615)) ([bd895d7](https://github.com/Langspan/LangSpan.dev/commit/bd895d7bd73325348fdced9a0c0d08b90f56a496))
* an evidence report of person-touches per merged change ([#529](https://github.com/Langspan/LangSpan.dev/issues/529)) ([#616](https://github.com/Langspan/LangSpan.dev/issues/616)) ([a68e5c4](https://github.com/Langspan/LangSpan.dev/commit/a68e5c405ebd32e5683a33f9fc45dfc4c09807cf))
* the langspan arm runs push contention through landing ([#611](https://github.com/Langspan/LangSpan.dev/issues/611)) ([#620](https://github.com/Langspan/LangSpan.dev/issues/620)) ([38cbd17](https://github.com/Langspan/LangSpan.dev/commit/38cbd17baa10bc7f479ef1644ebae57a6049c640))
* write wire error codes through an ErrorCode enum with a committed list ([#367](https://github.com/Langspan/LangSpan.dev/issues/367)) ([#612](https://github.com/Langspan/LangSpan.dev/issues/612)) ([a9dbdae](https://github.com/Langspan/LangSpan.dev/commit/a9dbdae8a34cb59f7a3c3490c0a355c42d9fdcdf))


### Bug fixes

* landing refuses a push hidden in a substitution, eval or sh -c ([#610](https://github.com/Langspan/LangSpan.dev/issues/610)) ([#613](https://github.com/Langspan/LangSpan.dev/issues/613)) ([f3c02a8](https://github.com/Langspan/LangSpan.dev/commit/f3c02a8f5b75f9585618c8a3bede4e1d0f6ff908))

## [0.10.0](https://github.com/Langspan/LangSpan.dev/compare/v0.9.1...v0.10.0) (2026-11-28)


### ⚠ BREAKING CHANGES

* the seven owner-grant commands are refused until the owner sets "owner_grants": true in the state directory's config.json. Set it, run the command, then set it back to false (docs/usage/configuration-and-limits.md).

### Features

* a one-command install script ([#261](https://github.com/Langspan/LangSpan.dev/issues/261)) ([#583](https://github.com/Langspan/LangSpan.dev/issues/583)) ([2357bdf](https://github.com/Langspan/LangSpan.dev/commit/2357bdfaa63f2072c86d45d8fa346cc457da4850))
* clients ignore fields they do not know ([#332](https://github.com/Langspan/LangSpan.dev/issues/332)) ([#595](https://github.com/Langspan/LangSpan.dev/issues/595)) ([f53a3b4](https://github.com/Langspan/LangSpan.dev/commit/f53a3b4642714dcd00d42fc7e172bc9ff8b2cd0e))
* draw the dashboard's Live view with the hero's renderer ([#491](https://github.com/Langspan/LangSpan.dev/issues/491), slice 2) ([#563](https://github.com/Langspan/LangSpan.dev/issues/563)) ([dad71f9](https://github.com/Langspan/LangSpan.dev/commit/dad71f96f1b446232404ad4bc852c37ce6785bb1))
* owner-authority commands need the owner's own action ([#335](https://github.com/Langspan/LangSpan.dev/issues/335)) ([#596](https://github.com/Langspan/LangSpan.dev/issues/596)) ([9baa899](https://github.com/Langspan/LangSpan.dev/commit/9baa899b7bace8a5d55697caa4c3141508d6d56b))
* route an agent's push to the default branch to landing ([#536](https://github.com/Langspan/LangSpan.dev/issues/536)) ([#576](https://github.com/Langspan/LangSpan.dev/issues/576)) ([c8dc84e](https://github.com/Langspan/LangSpan.dev/commit/c8dc84ed667ba9d49bb25de2e1d889ceb96d2cf4))


### Bug fixes

* a report never delays an admission ([#581](https://github.com/Langspan/LangSpan.dev/issues/581)) ([#591](https://github.com/Langspan/LangSpan.dev/issues/591)) ([da95edc](https://github.com/Langspan/LangSpan.dev/commit/da95edcc1f709ebe7c9c5f396757092820e39605))
* main-red [#600](https://github.com/Langspan/LangSpan.dev/issues/600) ([#608](https://github.com/Langspan/LangSpan.dev/issues/608)) ([ead6a7e](https://github.com/Langspan/LangSpan.dev/commit/ead6a7e5a3fc047256a7b6f62cb5e3f1c1dc0a7c))

## [0.9.1](https://github.com/Langspan/LangSpan.dev/compare/v0.9.0...v0.9.1) (2026-11-28)


### Bug fixes

* bump fuzz/Cargo.lock with each release ([#571](https://github.com/Langspan/LangSpan.dev/issues/571)) ([#572](https://github.com/Langspan/LangSpan.dev/issues/572)) ([00ec40a](https://github.com/Langspan/LangSpan.dev/commit/00ec40a53a27bb9e142550d99a3ec93ebe5ef598))
* keep golden files and fixtures LF on Windows checkouts ([#568](https://github.com/Langspan/LangSpan.dev/issues/568)) ([#569](https://github.com/Langspan/LangSpan.dev/issues/569)) ([b385ceb](https://github.com/Langspan/LangSpan.dev/commit/b385ceb1e214ae6d4fb844c83b7f623a9fa66f26))
* tell a briefing item only once the hook has returned it ([#531](https://github.com/Langspan/LangSpan.dev/issues/531)) ([#573](https://github.com/Langspan/LangSpan.dev/issues/573)) ([b70394a](https://github.com/Langspan/LangSpan.dev/commit/b70394a05e99feedc7ba23e605c4e78e4542ad07))
* the open review follow-ups ([#575](https://github.com/Langspan/LangSpan.dev/issues/575)) ([1bbb571](https://github.com/Langspan/LangSpan.dev/commit/1bbb571bc5d0b8824dfc60848e5ed33cf187b9a2))

## [0.9.0](https://github.com/Langspan/LangSpan.dev/compare/v0.8.0...v0.9.0) (2026-11-28)


### Features

* a read-only cursor feed of coordinator events on the dashboard ([#502](https://github.com/Langspan/LangSpan.dev/issues/502)) ([ee724e3](https://github.com/Langspan/LangSpan.dev/commit/ee724e389b7c4bdaff1398c8a2530fad30f39702)), closes [#500](https://github.com/Langspan/LangSpan.dev/issues/500)
* add the shared-checkout arm to the coordination benchmark, with push attempts and rejections ([#543](https://github.com/Langspan/LangSpan.dev/issues/543)) ([#553](https://github.com/Langspan/LangSpan.dev/issues/553)) ([88e62a6](https://github.com/Langspan/LangSpan.dev/commit/88e62a6f1c593fd5282d469d063541001659c2fd))
* run a whole coordination benchmark matrix and write its results document ([#508](https://github.com/Langspan/LangSpan.dev/issues/508)) ([8d5adba](https://github.com/Langspan/LangSpan.dev/commit/8d5adba189d36c90776ffee702254326be80c547))
* tell two live sessions when their prompts are the same task ([#537](https://github.com/Langspan/LangSpan.dev/issues/537)) ([#547](https://github.com/Langspan/LangSpan.dev/issues/547)) ([bf7d81d](https://github.com/Langspan/LangSpan.dev/commit/bf7d81d3f14c93051f92a7024f44c84ec562392a))
* the Live view's model in the hero's shape, and /api/events v2 ([#491](https://github.com/Langspan/LangSpan.dev/issues/491), slice 1) ([#551](https://github.com/Langspan/LangSpan.dev/issues/551)) ([e245e5f](https://github.com/Langspan/LangSpan.dev/commit/e245e5f2a530fc9d14bc16887ae0927cd6c635ac))


### Bug fixes

* count the version being released as published only once tagged ([#518](https://github.com/Langspan/LangSpan.dev/issues/518)) ([#520](https://github.com/Langspan/LangSpan.dev/issues/520)) ([2968eb1](https://github.com/Langspan/LangSpan.dev/commit/2968eb15188c0cb49a9f2a5cf74948d920988bd6))
* end the hook's group when a signal reaches the stand-in while it starts the hook ([#303](https://github.com/Langspan/LangSpan.dev/issues/303)) ([#530](https://github.com/Langspan/LangSpan.dev/issues/530)) ([ff97058](https://github.com/Langspan/LangSpan.dev/commit/ff97058e9d112bbc09a8ebb2f9129803412c949e))
* main-red [#552](https://github.com/Langspan/LangSpan.dev/issues/552) ([#559](https://github.com/Langspan/LangSpan.dev/issues/559)) ([050afd1](https://github.com/Langspan/LangSpan.dev/commit/050afd10300410585d2fa9b429011670d2bcab09))
* the between-step watcher ends at once outside an interactive Claude Code session ([#534](https://github.com/Langspan/LangSpan.dev/issues/534)) ([#544](https://github.com/Langspan/LangSpan.dev/issues/544)) ([7d72abf](https://github.com/Langspan/LangSpan.dev/commit/7d72abf1009e2b23d4905d38a04d2985d45126d5))

## [0.8.0](https://github.com/Langspan/LangSpan.dev/compare/v0.7.0...v0.8.0) (2026-11-27)


### Features

* answer which peer worktrees' uncommitted files call a renamed name ([#476](https://github.com/Langspan/LangSpan.dev/issues/476)) ([42972cb](https://github.com/Langspan/LangSpan.dev/commit/42972cbee944b725103d933003140dee9598398a))
* hold a rename once when other worktrees have uncommitted callers ([#482](https://github.com/Langspan/LangSpan.dev/issues/482)) ([7be1cf2](https://github.com/Langspan/LangSpan.dev/commit/7be1cf2b28c10e2be6d2e2f46bcbf8009086ab20))
* ratchet the count of index and slice expressions in production code ([#446](https://github.com/Langspan/LangSpan.dev/issues/446)) ([83f253c](https://github.com/Langspan/LangSpan.dev/commit/83f253c1d44b7a51f547ce0f952abda6a1b75cad))
* report stale-name writes and time to the last stale caller fixed ([#213](https://github.com/Langspan/LangSpan.dev/issues/213)) ([#497](https://github.com/Langspan/LangSpan.dev/issues/497)) ([65b660c](https://github.com/Langspan/LangSpan.dev/commit/65b660c99b5dd4bf4b7a6861ccbfb57a7ada236a))


### Bug fixes

* count a between-step notice in notice_before_write ([#194](https://github.com/Langspan/LangSpan.dev/issues/194)) ([#441](https://github.com/Langspan/LangSpan.dev/issues/441)) ([35f1065](https://github.com/Langspan/LangSpan.dev/commit/35f1065944880513233c80f073db9595c23d5ff3)), closes [#262](https://github.com/Langspan/LangSpan.dev/issues/262)
* count index and slice expressions across a comment ([#454](https://github.com/Langspan/LangSpan.dev/issues/454)) ([824cc1c](https://github.com/Langspan/LangSpan.dev/commit/824cc1c86f757d1f1483c67435461c19e4b51085))
* keep a workspace's scan request when it was scanned moments ago ([#443](https://github.com/Langspan/LangSpan.dev/issues/443)) ([3bb8a30](https://github.com/Langspan/LangSpan.dev/commit/3bb8a30e7212476e0411bee73fd450af932de05c)), closes [#146](https://github.com/Langspan/LangSpan.dev/issues/146)
* keep bounded redaction within a limit shorter than the mark ([#442](https://github.com/Langspan/LangSpan.dev/issues/442)) ([bece9dc](https://github.com/Langspan/LangSpan.dev/commit/bece9dc6e08a59b11835650068568f2126e57c68)), closes [#392](https://github.com/Langspan/LangSpan.dev/issues/392)
* review follow-ups: kill timed-out check groups ([#257](https://github.com/Langspan/LangSpan.dev/issues/257)), page past unread events ([#259](https://github.com/Langspan/LangSpan.dev/issues/259)) ([#480](https://github.com/Langspan/LangSpan.dev/issues/480)) ([92e89a9](https://github.com/Langspan/LangSpan.dev/commit/92e89a9655ac0ae859a6ded3b8829e17a1df5be8))

## [0.7.0](https://github.com/Langspan/LangSpan.dev/compare/v0.6.0...v0.7.0) (2026-11-27)


### Features

* classify commands by authority and check the socket peer's user ([#428](https://github.com/Langspan/LangSpan.dev/issues/428)) ([3046486](https://github.com/Langspan/LangSpan.dev/commit/30464860481a8ba1fd7ee3cb37bc546e8d5d461d))

## [0.6.0](https://github.com/Langspan/LangSpan.dev/compare/v0.5.1...v0.6.0) (2026-11-27)


### Features

* tell the next session what happened since the last one (C10) ([#408](https://github.com/Langspan/LangSpan.dev/issues/408)) ([76e89be](https://github.com/Langspan/LangSpan.dev/commit/76e89beda904ba9b5f0a83cf6454e19354352c62))


### Bug fixes

* a coordinator thread that panics stops the coordinator ([#410](https://github.com/Langspan/LangSpan.dev/issues/410)) ([f427bfd](https://github.com/Langspan/LangSpan.dev/commit/f427bfd28f40aaba032d95da592f470b473ff977))
* an earlier build refuses a newer store with one clear line, and the docs say so ([#420](https://github.com/Langspan/LangSpan.dev/issues/420)) ([ee0947a](https://github.com/Langspan/LangSpan.dev/commit/ee0947ac85863cd6932683607a2f10eae6306555)), closes [#333](https://github.com/Langspan/LangSpan.dev/issues/333)
* bound the definition comparison ([#265](https://github.com/Langspan/LangSpan.dev/issues/265)) and keep every note's paths in anchor lookups ([#281](https://github.com/Langspan/LangSpan.dev/issues/281)) ([#405](https://github.com/Langspan/LangSpan.dev/issues/405)) ([43e00ac](https://github.com/Langspan/LangSpan.dev/commit/43e00acbba983a65201cb2cdbbf20dabd10fc614))
* count sessions in symlinked folders on macOS, and run the CLI transcripts on every platform ([#399](https://github.com/Langspan/LangSpan.dev/issues/399)) ([eacafa2](https://github.com/Langspan/LangSpan.dev/commit/eacafa223a2eecf0579a779a849ab66a772bbb58))
* make main green: machine-independent frame golden and a redaction edge case ([#421](https://github.com/Langspan/LangSpan.dev/issues/421)) ([5cdf546](https://github.com/Langspan/LangSpan.dev/commit/5cdf54615229a4f89896e5a13b83697d6e505d97))
* send older clients only the events they can read, and read responses tolerantly ([#415](https://github.com/Langspan/LangSpan.dev/issues/415)) ([9b84f23](https://github.com/Langspan/LangSpan.dev/commit/9b84f231da27033814326a722480668882e54aa8))
* uninstall stops the coordinator and names what it leaves ([#292](https://github.com/Langspan/LangSpan.dev/issues/292)) ([#418](https://github.com/Langspan/LangSpan.dev/issues/418)) ([1c23879](https://github.com/Langspan/LangSpan.dev/commit/1c238791793a02b2d99db5cb9e7ff921db051b5c))

## [0.5.1](https://github.com/Langspan/LangSpan.dev/compare/v0.5.0...v0.5.1) (2026-11-27)


### Bug fixes

* setup output a stranger can read ([#400](https://github.com/Langspan/LangSpan.dev/issues/400)) ([54a4fdf](https://github.com/Langspan/LangSpan.dev/commit/54a4fdf6384f17f29a53fa219635c1ca33278373))

## [0.5.0](https://github.com/Langspan/LangSpan.dev/compare/v0.4.0...v0.5.0) (2026-11-27)


### Features

* add a one-line install script and attach it to each release ([#377](https://github.com/Langspan/LangSpan.dev/issues/377)) ([04268ec](https://github.com/Langspan/LangSpan.dev/commit/04268ec5068c35848957b90d098aba1a8e8c54b3))
* add langspan demo, a real refusal with no agent, and name it after setup ([#295](https://github.com/Langspan/LangSpan.dev/issues/295)) ([80b3f9e](https://github.com/Langspan/LangSpan.dev/commit/80b3f9e9fb9e7788fa05de68f934ac4bcac376b1)), closes [#290](https://github.com/Langspan/LangSpan.dev/issues/290)
* negotiate named protocol capabilities instead of a version per feature ([#389](https://github.com/Langspan/LangSpan.dev/issues/389)) ([9dd7e9b](https://github.com/Langspan/LangSpan.dev/commit/9dd7e9b5fa2d3bd192fc0fba1337db7359daa1cc))
* outline first for whole reads of large files (A11) ([#272](https://github.com/Langspan/LangSpan.dev/issues/272)) ([62fdeeb](https://github.com/Langspan/LangSpan.dev/commit/62fdeeb0d2b0e2e1f1d7aa9519da5289750f1129))


### Bug fixes

* make main green: platform-independent CLI goldens and main.rs's ratchet baseline ([#395](https://github.com/Langspan/LangSpan.dev/issues/395)) ([24551ed](https://github.com/Langspan/LangSpan.dev/commit/24551edd9bbf33fc58d5bf1737e247e66dafc9a1))
* never let the between-step watcher refuse a prompt ([#288](https://github.com/Langspan/LangSpan.dev/issues/288)) ([#294](https://github.com/Langspan/LangSpan.dev/issues/294)) ([54a2d0d](https://github.com/Langspan/LangSpan.dev/commit/54a2d0d27de4dbd387cb683643c353fe91e83f67))

## [0.4.0](https://github.com/Langspan/LangSpan.dev/compare/v0.3.0...v0.4.0) (2026-11-27)


### Features

* anchor notes to a definition, with staleness and tags (E1) ([#273](https://github.com/Langspan/LangSpan.dev/issues/273)) ([f8ad02e](https://github.com/Langspan/LangSpan.dev/commit/f8ad02e6726cd62022bc3492e5535d8a0cb5fa1b))


### Bug fixes

* review follow-ups from ten pull requests ([#279](https://github.com/Langspan/LangSpan.dev/issues/279)) ([1c21437](https://github.com/Langspan/LangSpan.dev/commit/1c21437042e488ddd4106c6ee267584526f01b23))

## [0.3.0](https://github.com/Langspan/LangSpan.dev/compare/v0.2.0...v0.3.0) (2026-11-26)


### ⚠ BREAKING CHANGES

* remove Gemini CLI support; Antigravity is the Google host ([#264](https://github.com/Langspan/LangSpan.dev/issues/264))

### Features

* a coordination policy for each kind of refusal, with an opt-in wait for a current holder (B28) ([#232](https://github.com/Langspan/LangSpan.dev/issues/232)) ([f8f1c1f](https://github.com/Langspan/LangSpan.dev/commit/f8f1c1fe92ed79518592542a19fd26a8a2a9832e))
* ask before a write what changed in its symbols (B26) ([#210](https://github.com/Langspan/LangSpan.dev/issues/210)) ([820e660](https://github.com/Langspan/LangSpan.dev/commit/820e660a2c407bae23d9d6aeeb0d4a29eac82a34))
* brief only what changed since a session was last told ([#222](https://github.com/Langspan/LangSpan.dev/issues/222)) ([#242](https://github.com/Langspan/LangSpan.dev/issues/242)) ([0232b1a](https://github.com/Langspan/LangSpan.dev/commit/0232b1abd1402c2bfc1d71fce03d10333f6ae708))
* commit --mine evidence for Codex, Cursor and Gemini CLI, and a status --mine pointer (B7) ([#225](https://github.com/Langspan/LangSpan.dev/issues/225)) ([3c15b14](https://github.com/Langspan/LangSpan.dev/commit/3c15b14d0853313be8f425fbb0241fb784cc00d9))
* hold broad commits on every host's shell and read only the taken paths' journal (B6) ([#233](https://github.com/Langspan/LangSpan.dev/issues/233)) ([458bd58](https://github.com/Langspan/LangSpan.dev/commit/458bd58987280a592c0a64f5c9f77820f81917c4))
* index C# source files (D6, second language) ([#240](https://github.com/Langspan/LangSpan.dev/issues/240)) ([6863694](https://github.com/Langspan/LangSpan.dev/commit/686369473032037942e1cf188623ca2b1c14c4d6))
* leave a trail when a session ends and tell the next session once (C9) ([#236](https://github.com/Langspan/LangSpan.dev/issues/236)) ([d17c1a6](https://github.com/Langspan/LangSpan.dev/commit/d17c1a6d950bafa5f797df139ff999426050eb53))
* measure the K1 benchmark's cost to a correct result with one repair round ([#224](https://github.com/Langspan/LangSpan.dev/issues/224)) ([82779d7](https://github.com/Langspan/LangSpan.dev/commit/82779d7784b0395652359674795364f5cdb4cde7))
* name definitions a clean combination breaks, on request (D9) ([#258](https://github.com/Langspan/LangSpan.dev/issues/258)) ([54fa757](https://github.com/Langspan/LangSpan.dev/commit/54fa757d28bb499dc36b461d599a5f2ae7ed822b))
* paths between symbols and a repository map (D3) ([#252](https://github.com/Langspan/LangSpan.dev/issues/252)) ([2c510dc](https://github.com/Langspan/LangSpan.dev/commit/2c510dc41944e208349c1dfe0f97c5e28ff3af86))
* protect a peer's recent lines from unread shell and whole-file writes (B4) ([#271](https://github.com/Langspan/LangSpan.dev/issues/271)) ([0e52ec0](https://github.com/Langspan/LangSpan.dev/commit/0e52ec031ec2a979944782e38652a3ede1f3c41c))
* rank the code briefing and name each definition's dependents (C2) ([#227](https://github.com/Langspan/LangSpan.dev/issues/227)) ([23cac44](https://github.com/Langspan/LangSpan.dev/commit/23cac44ebe44d97b92e7f227674190ffc54e1b12))
* remove Gemini CLI support; Antigravity is the Google host ([#264](https://github.com/Langspan/LangSpan.dev/issues/264)) ([7af8526](https://github.com/Langspan/LangSpan.dev/commit/7af852643bdb1627fac1fc41c07ab253e5140278)), closes [#246](https://github.com/Langspan/LangSpan.dev/issues/246) [#195](https://github.com/Langspan/LangSpan.dev/issues/195)
* report a coordinator and hook binary of different versions in doctor (I5) ([#248](https://github.com/Langspan/LangSpan.dev/issues/248)) ([46fc3ad](https://github.com/Langspan/LangSpan.dev/commit/46fc3adf091459f880c6f19eeecb8d85378781f3))
* report identifier renames, adapt them on request, and rebase landings (F5) ([#254](https://github.com/Langspan/LangSpan.dev/issues/254)) ([d3f2b7c](https://github.com/Langspan/LangSpan.dev/commit/d3f2b7ccf81f5687fde6b4e4d58122d8b805390f))
* show what a session did after each refusal in the report (H9) ([#237](https://github.com/Langspan/LangSpan.dev/issues/237)) ([a9b6f88](https://github.com/Langspan/LangSpan.dev/commit/a9b6f880bc6fc3a656dfb4a876e27d303fcada09))
* tell interface notices between a Claude Code session's steps ([#214](https://github.com/Langspan/LangSpan.dev/issues/214)) ([#260](https://github.com/Langspan/LangSpan.dev/issues/260)) ([bf38316](https://github.com/Langspan/LangSpan.dev/commit/bf3831665f95ae709f370cf72c376fa76e5c2f2a))
* tell other worktrees about committed but unmerged interface changes ([#220](https://github.com/Langspan/LangSpan.dev/issues/220)) ([000360e](https://github.com/Langspan/LangSpan.dev/commit/000360e71c407a7466c1719e1d1b5b867d6ffa3b))
* track renames so history and notices follow the new name (D7) ([#203](https://github.com/Langspan/LangSpan.dev/issues/203)) ([89af39c](https://github.com/Langspan/LangSpan.dev/commit/89af39cf9d453818aeb50603fb35753a213d8178))


### Bug fixes

* make the K1 discovered_change interface change unavoidable and report change_not_made ([#219](https://github.com/Langspan/LangSpan.dev/issues/219)) ([6572357](https://github.com/Langspan/LangSpan.dev/commit/657235735846bfcb79da3d1229f1fdc29416900b)), closes [#218](https://github.com/Langspan/LangSpan.dev/issues/218)
* stop test coordinators on every exit path, and when their state folder goes ([#251](https://github.com/Langspan/LangSpan.dev/issues/251)) ([a65ba50](https://github.com/Langspan/LangSpan.dev/commit/a65ba50c7a5287a9d8cc9d576631acf8760469f8))

## [0.2.0](https://github.com/Langspan/LangSpan.dev/compare/v0.1.0...v0.2.0) (2026-11-26)


### Features

* a coordination report per session and host (H8) ([#183](https://github.com/Langspan/LangSpan.dev/issues/183)) ([efa5f8b](https://github.com/Langspan/LangSpan.dev/commit/efa5f8b753a5485e22de6a6386421d66325b5fd2))
* a K1 family whose interface change no task text names, a staggered start, and no auto memory ([#215](https://github.com/Langspan/LangSpan.dev/issues/215)) ([da308e2](https://github.com/Langspan/LangSpan.dev/commit/da308e2c2e165a2490b3b8beb54576b972588f47))
* a LangSpan block for AGENTS.md and rules files (I7) ([#155](https://github.com/Langspan/LangSpan.dev/issues/155)) ([6723e30](https://github.com/Langspan/LangSpan.dev/commit/6723e300557e03dae957c29e2ed55471d507df01))
* a monthly refusal count, langspan count (H5) ([#151](https://github.com/Langspan/LangSpan.dev/issues/151)) ([c59310a](https://github.com/Langspan/LangSpan.dev/commit/c59310aff251f7e8149005274ad1394acee58638))
* a shorter MCP tool list on hooked hosts (I11) ([#182](https://github.com/Langspan/LangSpan.dev/issues/182)) ([980f4c4](https://github.com/Langspan/LangSpan.dev/commit/980f4c4d3066532f8275e8048ce0f485fc096e6d))
* add the K1 coordination benchmark driver, fixture and oracle ([#184](https://github.com/Langspan/LangSpan.dev/issues/184)) ([4b39f89](https://github.com/Langspan/LangSpan.dev/commit/4b39f89707b1a71e4e751f076e3fdbdec94c185b))
* alert writes whose calls no longer fit a peer's signature, and follow renames (B9, B10) ([#179](https://github.com/Langspan/LangSpan.dev/issues/179)) ([4eb775b](https://github.com/Langspan/LangSpan.dev/commit/4eb775b21c2fa390c87f00063707a2dc3d83cc33))
* an Antigravity host adapter (A18) ([#140](https://github.com/Langspan/LangSpan.dev/issues/140)) ([d4f1887](https://github.com/Langspan/LangSpan.dev/commit/d4f188711ac9527d2d822adf77f4a27e87e88dcd))
* ask who received a message (E12) ([#186](https://github.com/Langspan/LangSpan.dev/issues/186)) ([43a35f4](https://github.com/Langspan/LangSpan.dev/commit/43a35f479640766d4a96c84d53438f21aa0ef621)), closes [#67](https://github.com/Langspan/LangSpan.dev/issues/67)
* desktop notices for refusals, failed checks and waiting handoffs ([#145](https://github.com/Langspan/LangSpan.dev/issues/145)) ([fba8ff0](https://github.com/Langspan/LangSpan.dev/commit/fba8ff0673fe2efc4c72eb1041d00a809eb7fb29))
* export and import the source index (D5) ([#185](https://github.com/Langspan/LangSpan.dev/issues/185)) ([8e0b37f](https://github.com/Langspan/LangSpan.dev/commit/8e0b37f861709e415df8eafbb066ec6f35b8b423))
* index Java source files (D6, first language) ([#189](https://github.com/Langspan/LangSpan.dev/issues/189)) ([af098f0](https://github.com/Langspan/LangSpan.dev/commit/af098f0b2c644497dbb04451e4851539512cfa1d))
* keep sessions current from recent hook runs, and probe processes on macOS (J12) ([#160](https://github.com/Langspan/LangSpan.dev/issues/160)) ([215b201](https://github.com/Langspan/LangSpan.dev/commit/215b201da3616a659546ad8b7fc296129fa639a5))
* learn which tests flip on unchanged code (F2) ([#125](https://github.com/Langspan/LangSpan.dev/issues/125)) ([fd9391b](https://github.com/Langspan/LangSpan.dev/commit/fd9391bd3e9acd3d47a1d1c10aa7d04b7e2d3fa9))
* let a session adopt an ended session's uncommitted work ([#176](https://github.com/Langspan/LangSpan.dev/issues/176)) ([22e9735](https://github.com/Langspan/LangSpan.dev/commit/22e97353c2deb4a3138ac283072d4b961742438e))
* move, switch and remove a workspace (G6) ([#134](https://github.com/Langspan/LangSpan.dev/issues/134)) ([c943cb2](https://github.com/Langspan/LangSpan.dev/commit/c943cb245ba516d787ca6ee5bb98d8945806129a))
* rebuild the dashboard as LangSpan Live ([#199](https://github.com/Langspan/LangSpan.dev/issues/199)) ([b264b7d](https://github.com/Langspan/LangSpan.dev/commit/b264b7dc01679622f7b6cd8e6484bcf4e16a670d))
* retention limits for the event log (J7) ([#117](https://github.com/Langspan/LangSpan.dev/issues/117)) ([f48b57b](https://github.com/Langspan/LangSpan.dev/commit/f48b57b5aece4d4eaf169d21ef9f6e6cbdb364d9))
* run the wider check when an interface changes (F3) ([#190](https://github.com/Langspan/LangSpan.dev/issues/190)) ([d354bc1](https://github.com/Langspan/LangSpan.dev/commit/d354bc191e7418a9d0ef71cc38d9692957b7d4ec))
* say which tests a write broke (F1) ([#192](https://github.com/Langspan/LangSpan.dev/issues/192)) ([2090d68](https://github.com/Langspan/LangSpan.dev/commit/2090d68df1f7d76553092b4e4931b7571c36bf68))
* set up in one command and keep the coordinator running ([#178](https://github.com/Langspan/LangSpan.dev/issues/178)) ([ef94746](https://github.com/Langspan/LangSpan.dev/commit/ef947469829e2441762f878e301067a2fe98367f))
* show a message a briefing cut, in full (E13) ([#120](https://github.com/Langspan/LangSpan.dev/issues/120)) ([dc17e52](https://github.com/Langspan/LangSpan.dev/commit/dc17e525fbfe78ee45bfc4aa9fce1e0e833fb553))
* show peers where a session is looking before it writes (A13) ([#156](https://github.com/Langspan/LangSpan.dev/issues/156)) ([822095d](https://github.com/Langspan/LangSpan.dev/commit/822095dd8fee39bd72596683a29f803dccc73bd1))
* show the history of a definition with langspan graph history (D4) ([#157](https://github.com/Langspan/LangSpan.dev/issues/157)) ([b0b7fdd](https://github.com/Langspan/LangSpan.dev/commit/b0b7fdd204d4023f25b1222620bd27ba1ab7aab5))
* tell a new session what changed recently in the repository (C3) ([#181](https://github.com/Langspan/LangSpan.dev/issues/181)) ([3702059](https://github.com/Langspan/LangSpan.dev/commit/3702059919ddd15dc59cc295678eda08d922c0a1))
* tell dependents about another worktree's uncommitted signatures (C7) ([#180](https://github.com/Langspan/LangSpan.dev/issues/180)) ([f8ecd24](https://github.com/Langspan/LangSpan.dev/commit/f8ecd24ee0301d1a7025a12b5ffea3204993b828))
* withdraw a sent message and tell its readers to disregard it ([#150](https://github.com/Langspan/LangSpan.dev/issues/150)) ([3d2cfb4](https://github.com/Langspan/LangSpan.dev/commit/3d2cfb4a78750b7ede8c156174342ee6cdad7d9c)), closes [#66](https://github.com/Langspan/LangSpan.dev/issues/66)


### Bug fixes

* bring the skill back under the host size limit ([#204](https://github.com/Langspan/LangSpan.dev/issues/204)) ([ab59259](https://github.com/Langspan/LangSpan.dev/commit/ab59259e43a658ed38ff403ec52b5a84d2ade323))
* coordinate Antigravity 1.5.14's real tools and answers ([#191](https://github.com/Langspan/LangSpan.dev/issues/191)) ([dc134bf](https://github.com/Langspan/LangSpan.dev/commit/dc134bf8ec2f8a48da3fe8681eadf7243e2b7da1))
* create the daemon socket owner-only before clients can see it ([#206](https://github.com/Langspan/LangSpan.dev/issues/206)) ([230c7b4](https://github.com/Langspan/LangSpan.dev/commit/230c7b403d5bbea8e5f1c0a08bd18c7b5c6b265f)), closes [#205](https://github.com/Langspan/LangSpan.dev/issues/205)
* don't tell a session its checkout changed when its own Git command changed it ([#149](https://github.com/Langspan/LangSpan.dev/issues/149)) ([d92b92b](https://github.com/Langspan/LangSpan.dev/commit/d92b92b73ce2aecb2d502f11221f57107628d1b7))
* indentation and string spacing are content, not formatting; tell sessions when files changed with no hook reported ([#162](https://github.com/Langspan/LangSpan.dev/issues/162)) ([0c57514](https://github.com/Langspan/LangSpan.dev/commit/0c57514d767cad5f8c54f44875e1664a6f9bf1de))
* isolate K1 benchmark sessions, sum every result and make hedges fail ([#211](https://github.com/Langspan/LangSpan.dev/issues/211)) ([fba5277](https://github.com/Langspan/LangSpan.dev/commit/fba5277f13546a5f926d851cc9324166c35df314))
* main's Go output classification and the benchmark dry run ([#216](https://github.com/Langspan/LangSpan.dev/issues/216)) ([13e0396](https://github.com/Langspan/LangSpan.dev/commit/13e03962f00bab14c7780560bdd8f708903fff57))
* make the K1 harness arms distinguishable ([#193](https://github.com/Langspan/LangSpan.dev/issues/193), [#188](https://github.com/Langspan/LangSpan.dev/issues/188)) ([#197](https://github.com/Langspan/LangSpan.dev/issues/197)) ([d6c9912](https://github.com/Langspan/LangSpan.dev/commit/d6c9912e50079b44477f138497448cf41bb3dce4))
* make the scan-bounds and following-briefings tests independent of machine speed ([#200](https://github.com/Langspan/LangSpan.dev/issues/200)) ([#202](https://github.com/Langspan/LangSpan.dev/issues/202)) ([a8a566d](https://github.com/Langspan/LangSpan.dev/commit/a8a566d43b2ef2095e2cd1cae274a9f068ae8e57))
* tell a peer in another worktree of a rename at the write that calls it ([#209](https://github.com/Langspan/LangSpan.dev/issues/209)) ([0518671](https://github.com/Langspan/LangSpan.dev/commit/05186715a74d8313e1b8759a9ecb6ecd6acb0c63))
* treat a checkout reached through a symbolic link as the same checkout ([#174](https://github.com/Langspan/LangSpan.dev/issues/174)) ([a7d58bb](https://github.com/Langspan/LangSpan.dev/commit/a7d58bbb598819f35e0fdf4dc36b7dada84cfe1e))

## 0.1.0 (2026-11-25)


### Features

* a daily summary, langspan today (H4) ([#116](https://github.com/Langspan/LangSpan.dev/issues/116)) ([8d32192](https://github.com/Langspan/LangSpan.dev/commit/8d3219241d572a28a1f4cf9a39e2dd018761206f))
* a LangSpan skill that teaches agents how to work with it ([#100](https://github.com/Langspan/LangSpan.dev/issues/100)) ([c95b6c3](https://github.com/Langspan/LangSpan.dev/commit/c95b6c34c35fb1398ada1968bb3dd99309169139))
* a status line in Claude Code, sessions here and refusals today (H2) ([#122](https://github.com/Langspan/LangSpan.dev/issues/122)) ([7171a35](https://github.com/Langspan/LangSpan.dev/commit/7171a356e1274d47cabc7dad76e0cb952af416f8))
* look up a symbol with its calls, callers, digest and notes ([#104](https://github.com/Langspan/LangSpan.dev/issues/104)) ([0cc300b](https://github.com/Langspan/LangSpan.dev/commit/0cc300b9ba8d6be5662205b4a8415812b90fe958)), closes [#50](https://github.com/Langspan/LangSpan.dev/issues/50)
* notice agent hosts installed after LangSpan (A7) ([#133](https://github.com/Langspan/LangSpan.dev/issues/133)) ([d25b932](https://github.com/Langspan/LangSpan.dev/commit/d25b932d7d7d9f56835b0d1427e6ce642559e895))
* report where the source index is blind (D8) ([#113](https://github.com/Langspan/LangSpan.dev/issues/113)) ([917e4e4](https://github.com/Langspan/LangSpan.dev/commit/917e4e468a1b94bcd0250e0d81dc2a3035190081))
* search remembered notes with langspan recall (E2) ([#137](https://github.com/Langspan/LangSpan.dev/issues/137)) ([ed88996](https://github.com/Langspan/LangSpan.dev/commit/ed889963cdee2e7871dfa700f1a4d955b2f3d8dd))
* show a change's blast radius level by level with graph impact --depth (D2) ([#144](https://github.com/Langspan/LangSpan.dev/issues/144)) ([84fb497](https://github.com/Langspan/LangSpan.dev/commit/84fb497d1ca3ef038cc09a8132f9ff1ecb9fb736))
* status --mine, and a regression test for a session's new file (two sessions, skill only) ([#109](https://github.com/Langspan/LangSpan.dev/issues/109)) ([bb75626](https://github.com/Langspan/LangSpan.dev/commit/bb75626f33951522360530d68b460e34fd154c35))
* tell two sessions their tasks point at the same code before either writes ([#112](https://github.com/Langspan/LangSpan.dev/issues/112)) ([fdbb686](https://github.com/Langspan/LangSpan.dev/commit/fdbb686647365080a148f5c157e1a950fd951999)), closes [#45](https://github.com/Langspan/LangSpan.dev/issues/45)


### Bug fixes

* a long shell command no longer claims edits other sessions make while it runs ([#6](https://github.com/Langspan/LangSpan.dev/issues/6)) ([dd3a4c7](https://github.com/Langspan/LangSpan.dev/commit/dd3a4c761c7e6d1f1858c6de08114ec73d8a441e))
* a reformat keeps each line's author, so commit --mine works after a shared-checkout formatter run ([#154](https://github.com/Langspan/LangSpan.dev/issues/154)) ([a811329](https://github.com/Langspan/LangSpan.dev/commit/a811329746da3918968a32831394e27640208ba5))
* bound status and summaries (two sessions in one checkout) ([#102](https://github.com/Langspan/LangSpan.dev/issues/102)) ([a7e21f6](https://github.com/Langspan/LangSpan.dev/commit/a7e21f69ddf8a84b415bb3cae7c9b95ac3932daa))
* commit --mine attribution after formatters and unknown writes (two sessions in one checkout) ([#103](https://github.com/Langspan/LangSpan.dev/issues/103)) ([75ecd1f](https://github.com/Langspan/LangSpan.dev/commit/75ecd1f55df800c650e16a43efe394447a3f34af))
* commit --mine splits adjacent hunks and keeps a formatter's own lines (two sessions, skill only) ([#127](https://github.com/Langspan/LangSpan.dev/issues/127)) ([1321b16](https://github.com/Langspan/LangSpan.dev/commit/1321b16cf92703fbacb94bcaa1fbd631d6a880ac))
* coordinate Codex in a linked worktree with its own install ([#5](https://github.com/Langspan/LangSpan.dev/issues/5)) ([843da58](https://github.com/Langspan/LangSpan.dev/commit/843da58b2de1b64a25712ceb0cc5dd5ac8a10158))
* describe a second same-named definition as added, not as unchanged ([#138](https://github.com/Langspan/LangSpan.dev/issues/138)) ([c7d3571](https://github.com/Langspan/LangSpan.dev/commit/c7d35714c89886e16a21423852b696cc8921cc3f)), closes [#118](https://github.com/Langspan/LangSpan.dev/issues/118)
* doctor takes a state directory reached through a link for the same one ([#153](https://github.com/Langspan/LangSpan.dev/issues/153)) ([ef973db](https://github.com/Langspan/LangSpan.dev/commit/ef973db73600d112cb25f771df92003767617ecc))
* explain inconclusive MCP checks and relay Git errors from commit --mine ([#7](https://github.com/Langspan/LangSpan.dev/issues/7)) ([135cfdf](https://github.com/Langspan/LangSpan.dev/commit/135cfdf664dd4254e30a346be3285b5117e9851b))
* give each session from one prompt template its own task line, and tell sessions when a workspace-wide formatter rewrote their files ([#142](https://github.com/Langspan/LangSpan.dev/issues/142)) ([d8ce38f](https://github.com/Langspan/LangSpan.dev/commit/d8ce38fbe37bcd4e41b9f07ce0aa1c8972829651))
* keep every MCP tool reply within one frame ([#152](https://github.com/Langspan/LangSpan.dev/issues/152)) ([7be0701](https://github.com/Langspan/LangSpan.dev/commit/7be0701a5002faa34ec6b7afdcfe4f44f234995f)), closes [#143](https://github.com/Langspan/LangSpan.dev/issues/143)
* keep one list of the MCP tools instead of hand-written counts ([#119](https://github.com/Langspan/LangSpan.dev/issues/119)) ([c1649de](https://github.com/Langspan/LangSpan.dev/commit/c1649deb25b28c25d3afb01057be4569f884f66a)), closes [#115](https://github.com/Langspan/LangSpan.dev/issues/115)
* name the session and shell command when another session's formatter changed a file ([#132](https://github.com/Langspan/LangSpan.dev/issues/132)) ([011d9d2](https://github.com/Langspan/LangSpan.dev/commit/011d9d2800339137f6f22ed9b85dbef451fd47c8)), closes [#107](https://github.com/Langspan/LangSpan.dev/issues/107)
* redact a check's recorded command line ([#10](https://github.com/Langspan/LangSpan.dev/issues/10)) ([3aad52b](https://github.com/Langspan/LangSpan.dev/commit/3aad52bf5716599b7859be98600623ac9d59c22f))
* run release checks on the component release branch ([#123](https://github.com/Langspan/LangSpan.dev/issues/123)) ([326c63b](https://github.com/Langspan/LangSpan.dev/commit/326c63b55d82abe7f45083795d32c28eddc3ee4a))
* uninstall removes a hooks file left holding only LangSpan's entries ([#148](https://github.com/Langspan/LangSpan.dev/issues/148)) ([3a80b89](https://github.com/Langspan/LangSpan.dev/commit/3a80b89a5508f49303f0b8aed6d4821bfcb44962))
