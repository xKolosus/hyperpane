# Noto subsets for the fallback picture

`tests/golden.rs` (`font_fallback_draws_every_script`) registers these as the app's fallback
fonts, so its picture uses no system font and holds byte for byte on any machine.

| File | From | Characters |
|---|---|---|
| `NotoSans-Regular.subset.ttf` | `ofl/notosans/NotoSans[wdth,wght].ttf` | Greek, Cyrillic, Devanagari |
| `NotoSansSymbols2-Regular.subset.ttf` | `ofl/notosanssymbols2/NotoSansSymbols2-Regular.ttf` | ⌘ ★ ☎ ⚠ ✉ ✓ |
| `NotoSansMath-Regular.subset.ttf` | `ofl/notosansmath/NotoSansMath-Regular.ttf` | ∑ ∞ ≈ |
| `NotoSansSC-Regular.subset.ttf` | `ofl/notosanssc/NotoSansSC[wght].ttf` | the test's Chinese and Japanese |
| `NotoSansKR-Regular.subset.ttf` | `ofl/notosanskr/NotoSansKR[wght].ttf` | the test's Korean |

- **Source:** github.com/google/fonts, branch main, fetched 2026-12-10.
- **How they were cut:** with fontTools. Variable fonts were instanced at weight 400 (default
  width), then subset to the characters in `tests/golden.rs`, `examples/common/` and `src/`
  that Figtree, Figtree Tab or Source Serif 4 lack. All layout features and names were kept,
  and hinting was dropped.
- **Licence:** each family is under the SIL Open Font License 1.1, in its `OFL-<family>.txt`
  beside the fonts. The subsets are Modified Versions under the licence and keep their Noto
  names. Noto Sans, Symbols 2 and Math declare no Reserved Font Name; SC and KR (from Adobe's
  Source Han Sans) reserve the name "Source", which these fonts' names do not use.
