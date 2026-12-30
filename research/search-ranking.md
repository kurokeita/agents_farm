# Search: how to match and rank

Researched 2026-12-30. Question: which way of matching and ranking fits Search (opened with `/`, finds a work item, a project or a panel from typed text)?

**Answer: the app's own rule (a), with one tier added.** No library ranks an exact ref first without a wrapper that is the own rule again. Details and the one open decision are at the end.

## How this was checked

- Each library was installed from npm into a scratch folder outside the repository, at the latest stable version. Claims marked **[src]** come from the published package's own source or README in that tarball. Claims marked **[run]** come from one Node 26 script over 13 sample items and 9 queries. Claims marked **[npm]** come from `npm view`.
- Sizes are `gzip -9` of the minified file that the package ships. Bundlephobia was not consulted.
- The sample list held these traps for the query `204`: ref `#204`; ref `#2041`; ref `1204`; a title with `2048`; a title with 2, 0 and 4 spread out ("Fix 2 of 10 flaky tests in 4 suites"). List order put `#2041` and the `2048` title before `#204`, so a library that only keeps list order on a tie shows it.
- Each work item was searched as `ref + " " + title` (fzf, uFuzzy, cmdk) or as two keys `ref`, `title` (fuse.js, match-sorter).

## Results of the run [run]

First results per query. "none" means no result.

| Query | (a) own rule | fzf 0.5.2 | fuse.js 7.5.0 defaults | uFuzzy 1.0.19 defaults | match-sorter 8.4.8 | cmdk 1.1.1 `defaultFilter` |
| --- | --- | --- | --- | --- | --- | --- |
| `204` | **#204**, #2041, 2048 title, 1204, spread title | #2041, 2048 title, **#204** | #2041, **#204**, 1204 | **#204**, #2041, 2048 title | 2048 title, **#204**, #2041 | 2048 title, #2041, **#204** |
| `#204` | **#204**, #2041 | #2041, **#204** | **#204**, #2041, then 5 unrelated | **#204**, #2041 | **#204**, #2041 | #2041, **#204** |
| `47362` | AB#47362 | AB#47362 | AB#47362 | AB#47362 | AB#47362 | AB#47362 |
| `ab47` | AB#47362 | AB#47362 | AB#47362 | none | AB#47362 | AB#47362 |
| `kbnav` | Keyboard navigation | Keyboard navigation | Keyboard navigation, Kanban view | none | Keyboard navigation | Keyboard navigation, Kanban view |
| `key nav` | Keyboard navigation, Key hints | same | **Seed bag**, Keyboard navigation, Key hints | same as (a) | same as (a) | Key hints, Keyboard navigation |
| `set` | #2041 Settings pane, Reset, Offset, Unsettled, **panel Settings 5th** | #2041 Settings pane, panel Settings | panel Settings, #2041, Unsettled | panel Settings, #2041, Reset | panel Settings, #2041, Offset | panel Settings, #2041, Search sheet |
| `keybaord` (typo) | Keyboard navigation, by luck | same, by luck | Keyboard navigation | none (found with `intraMode: 1`) | same, by luck | Keyboard navigation |
| `serach` (typo) | none | none | Search sheet, then 3 unrelated | none (found with `intraMode: 1`) | none | Key hints, Search sheet |

"By luck": the letters of `keybaord` happen to appear in order across "Keyboard navigation around". A subsequence match does not handle a swapped pair in general, as `serach` shows.

Time per query over 3,000 items, query `kbnav`, Node 26, 20 runs, no warm-up: own subsequence scan 1.8 ms, uFuzzy 0.2 ms, cmdk scorer 32 ms, match-sorter 44 ms, fzf 50 ms, fuse.js 195 ms. Browser timings were not measured.

## Each candidate

### (a) The app's own rule

- **Ref vs title:** the only candidate that put `#204` first for `204` and for `#204`, because "exact ref" is a tier of its own. [run]
- **Spec and tests:** the rule is the spec. Each tier is one sentence and one test.
- **Size, license, upkeep:** about 25 lines in the run's version, no dependency.
- **Ranges:** it has to compute them. For an unbroken match, `indexOf` gives the range. For a broken match, the leftmost letter positions do.
- **Pitfalls found:**
  - `set` put the panel "Settings" fifth, under "Reset", "Offset" and "Unsettled", because those sit in the project on screen and a panel has no project. Every library put it first or second. [run]
  - No typo tolerance beyond letters left out.
  - A short query such as `204` also matches every title with those digits spread out. They rank last, but the list is long. [run]

### fzf-for-js (`fzf`)

- **Ref vs title:** `#204`, `#2041` and the `2048` title got the same score for `204`. With the default `tiebreakers: []` the tie falls back to list order, so `#204` came third. [src] [run] With `byStartAsc, byLengthAsc` it came second, behind `#2041`, because the length compared is the whole string and that item's title is shorter. [run] It has no notion of an exact ref.
- **Spec and tests:** the score is a port of fzf's v2 algorithm with bonuses for word boundaries, camel case and runs. Not statable in a few sentences. Results can be pinned in tests, the rule cannot.
- **Size:** ships no minified build. The unminified ES file is 36.1 kB, 8.4 kB gzipped; minified size not measured. No dependencies. [src]
- **Release:** 0.5.2, April 2023. No release since. [npm] License BSD-3-Clause.
- **Ranges:** yes, `positions`, a set of matched indexes. [run]
- **Pitfalls:** default casing is `smart-case`, so an uppercase letter in the query makes the match case sensitive. [src] The slowest but one in the timing above.

### fuse.js

- **Ref vs title:** `#2041` ranked above `#204` for `204`. `#204` won only when the query was `#204`. [run]
- **Spec and tests:** a Bitap approximate match scored by error count and distance from an expected position, then combined across keys with a field-length norm. Not statable in a few sentences.
- **Size:** `fuse.min.mjs` 26.1 kB, 9.2 kB gzipped. `fuse.basic.min.mjs` 19.3 kB, 7.3 kB gzipped. [src]
- **Release:** 7.5.0, July 2026, with 7.6.0 betas in December 2026. Active. [npm] License Apache-2.0.
- **Ranges:** yes, with `includeMatches: true`, as `indices` per key. [run]
- **Pitfalls:** defaults are `threshold: 0.6`, `location: 0`, `distance: 100`, `ignoreLocation: false`. [src] At these defaults `key nav` put "Seed bag" first, `#204` returned 5 unrelated items and `serach` returned 3. [run] With `ignoreLocation: true, threshold: 0.3` the noise went away, and so did every result for `kbnav` and `key nav`. [run] It is an edit-distance match, not the "letters in order" match that the dev chose. Slowest in the timing above.

### uFuzzy (`@leeoniya/ufuzzy`)

- **Ref vs title:** put `#204` first for `204` and `#204`. [run]
- **Spec and tests:** the README states its rules in prose, but they are many options (`intraMode`, `intraIns`, `interIns`, `intraChars` and more).
- **Size:** `uFuzzy.iife.min.js` 8.4 kB, 4.0 kB gzipped. No dependencies. [src]
- **Release:** 1.0.19, August 2025. [npm] License MIT.
- **Ranges:** yes, `info.ranges`, as start and end pairs. [run]
- **Pitfalls:** it matches each typed term inside one word. `kbnav` and `ab47` found nothing, also with `intraIns: Infinity`. [run] The README says the default mode needs each term's characters "in the same sequence" and offers `intraMode: 1` for one error per term. [src] So it does not do the across-words match that the dev chose.

### match-sorter

- **Ref vs title:** the `2048` title ranked above `#204` for `204`. [run] Cause: its tiers are equal, starts with, word starts with, contains, acronym, letters in order; a word starts only after a space, so `2048` after a space is "word starts with" and `204` after `#` is only "contains". [src]
- **Spec and tests:** the best of the libraries. Seven named tiers, ties broken by key order and then by the item's text. Statable in a few sentences.
- **Size:** `match-sorter.umd.min.js` 8.9 kB, 3.8 kB gzipped, plus the dependency `remove-accents`, not measured. [src]
- **Release:** 8.4.8, 28 December 2026. Active. [npm] License MIT.
- **Ranges:** no. It returns the sorted items only. [src]
- **Pitfalls:** it sorts ties by text, so "the existing order" needs a `baseSort` override. "Project on screen first" needs a custom `sorter`. [src]

### cmdk's matcher (`command-score`)

- **Ref vs title:** `#204` came third for `204` and second for `#204`. [run]
- **Spec and tests:** a recursive score that multiplies fixed weights: 1 for a continued run, 0.9 after a space or hyphen, 0.8 after other punctuation, 0.17 for a jump inside a word, with small penalties for skipped characters and a transposition rule. [src] Not statable in a few sentences.
- **Size:** the scorer chunk is 0.9 kB, 0.5 kB gzipped, but the package exports only its root, whose `defaultFilter` comes with the React components and four Radix packages. `index.mjs` alone is 11.3 kB, 4.4 kB gzipped, Radix not counted. [src] The app uses Base UI, not Radix.
- **Release:** 1.1.1, March 2025. [npm] License MIT.
- **Ranges:** no. It returns a number. [run]
- **Pitfalls:** it forgives transpositions, which also adds noise: `kbnav` returned "Kanban view", and `serach` ranked "Key hints" above "Search sheet". [run]

## Comparison

| | `204` puts #204 first | Letters in order across words (`kbnav`) | Rule fits a few spec sentences | Size gzipped | Last release | License | Ranges |
| --- | --- | --- | --- | --- | --- | --- | --- |
| (a) own rule | yes | yes | yes | about 25 lines | n/a | n/a | has to compute |
| fzf-for-js | no | yes | no | 8.4 kB unminified | Apr 2023 | BSD-3-Clause | yes |
| fuse.js | no | by edit distance, noisy | no | 7.3 to 9.2 kB | Jul 2026 | Apache-2.0 | yes |
| uFuzzy | yes | no | partly | 4.0 kB | Aug 2025 | MIT | yes |
| match-sorter | no | yes | yes | 3.8 kB + 1 dependency | Dec 2026 | MIT | no |
| cmdk scorer | no | yes, noisy | no | 0.5 kB, not importable alone | Mar 2025 | MIT | no |

## Recommendation

**Use the app's own rule (a), and add one tier: a match that starts at the start of a word ranks before a match in the middle of a word.**

Reasons:

1. Exact ref first is the one hard requirement, and only the own rule and uFuzzy meet it. uFuzzy then fails `kbnav` and `ab47`, the match style that the dev chose.
2. Every other library needs a wrapper for exact ref, project on screen and existing order. That wrapper is the own rule, with a library's opaque score in the middle of it.
3. The rule is its own spec: one sentence and one test per tier. A library's score can only be pinned by example.
4. It adds no dependency and was the second fastest at 3,000 items.

The added tier fixes the one fault the run found in (a): `set` ranked the panel "Settings" under "Reset", "Offset" and "Unsettled". Proposed order: exact ref; unbroken match at a word start; unbroken match elsewhere; broken match; then, inside each tier, the project on screen first; then the existing order.

**Open decision for the dev:** projects and panels have no project. Either the word-start tier above is enough to lift them (it is for `set`), or they count as "on screen". The run did not test the second choice.

**Cost accepted:** no typo tolerance for swapped or wrong letters. If that matters later, uFuzzy's `intraMode: 1` is the nearest fit, at the price of the across-words match.

## Not verified

- Bundlephobia and the libraries' websites were not read. Sizes are local `gzip -9` of shipped files; fzf's minified size and the size of `remove-accents` and of cmdk's Radix dependencies were not measured.
- Repository state (open issues, archived or not) was not checked. Maintenance is judged from npm release dates only.
- Timings are from Node, not a browser, on a synthetic list of 3,000 items.
- The run used 13 invented items. Real titles may produce ties and noise that it did not.
- The proposed word-start tier was not run; only rule (a) as stated in the question was.
- fuzzysort and other libraries outside the named five were not evaluated.
- Highlight ranges for the own rule were not prototyped.
