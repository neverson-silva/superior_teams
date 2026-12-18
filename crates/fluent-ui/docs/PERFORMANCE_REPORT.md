# Performance Report

No before/after application benchmark or GPUI frame profile was performed.
This crate does not change the running Superior app.

The theme resolver builds an immutable, copyable semantic snapshot when a
profile is selected. A component render consumes that snapshot directly and
does not parse JSON, resolve string aliases, or acquire a global lock. Upstream
values are frozen in generated tables. The per-theme resolution cost has not
been benchmarked, and no frame-time or memory claim is made.

Elevation descriptors create GPUI shadow values when a surface is built. A
future profiling pass should compare equal windows, platform, data, and build
profile before making optimization decisions.
