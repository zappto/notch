MIT License

Copyright (c) 2026 Jatevo Labs

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

---

`crates/notch-diorama/` is a port of Oyenza Studio's `crates/studio-diorama`
(source: oyenza-studio v0.2.33, MIT, Copyright (c) 2026 Jatevo Labs). Only the
crate name and the licence header note changed; the art, the moment model and
the tests are the reference's own.


`crates/notch-ui/src/icons/` carries vector icon path data and the SVG path
parser from Oyenza Studio (`crates/poni/src/icons.rs`,
`crates/poni-core/src/svgpath.rs`; MIT, Copyright (c) 2026 Jatevo Labs).

`crates/notch-core/src/lrc.rs` is a port of Oyenza Studio's
`crates/poni-core/src/lrc.rs` (source: oyenza-studio v0.2.33, MIT,
Copyright (c) 2026 Jatevo Labs). Only the crate path and doc header changed;
the parser, the lookup helpers and the tests are the reference's own.

`crates/notch-core/src/timeline.rs` is a port of Oyenza Studio's
`crates/poni-core/src/timeline.rs` (MIT, Copyright (c) 2026 Jatevo Labs): the
`Timeline`, `PendingSeek` and `LyricClock` types and their tests.

`crates/notch-core/src/prayer/` is a port of Oyenza Studio's
`crates/poni-core/src/prayer/{mod,adhan,world}.rs` and its tests (source:
oyenza-studio v0.2.33, MIT, Copyright (c) 2026 Jatevo Labs), and of Adhan
(adhan-js 4.4.6, MIT, Copyright (c) 2016 Batoul Apps) via that port.
`crates/notch-core/src/hijri/` is a port of Oyenza Studio's
`crates/poni-core/src/hijri/{mod,astro}.rs` and its tests (MIT, Copyright
(c) 2026 Jatevo Labs). The test fixture `places.json` is derived from Kemenag
RI's published prayer schedule; the add-on files `adzan.m4a` (Atcovi, CC
BY-SA 4.0) and `NOTICE.txt` are add-on data, not bundled in this repo.
Outside-Indonesia city lookup uses Open-Meteo's free geocoding API (data
derived from GeoNames, CC BY 4.0).

Adhan licence (MIT):

The MIT License (MIT)

Copyright (c) 2016 Batoul Apps

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
