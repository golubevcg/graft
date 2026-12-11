# RAW test samples

Real camera RAW files used by the `graft-raw` and `graft-render` tests, one per format family
(CR3, NEF, ARW, X-Trans RAF, ORF, RW2, DNG, linear DNG). They come from
[raw.pixls.us](https://raw.pixls.us) and are **CC0 (public domain)**; `samples.tsv` lists each
file's source URL and SHA-256.

They are not in git (about 200 MB). Fetch them with:

```
python tools/fetch-raw-samples.py
```

Tests that need a missing sample skip it (and say so).
