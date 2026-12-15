# References

`manifest.tsv` is **generated** by the oracle (`oracle references`, see `oracle/README.md`). Do not edit it by
hand. It has one line per corpus spec and suite: status, frame count, float count, and a hash of the frames (the
animation schedule included), plus the hash of the text-measure table.

The references themselves (about 62 MB) are not committed. CI regenerates them from the pinned LiveCharts, caches
them, and fails when they no longer match this manifest. A changed line in a pull request means that spec's
reference output changed. Reasons include a LiveCharts bump, a corpus edit, or an oracle change.
