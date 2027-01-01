# Third-party notices

OpenHero is MIT-licensed (see LICENSE). Its builds include the following
work under its own licence.

## ww2ogg (Rust port, crate `ww2ogg`), used to turn Wwise Vorbis audio into Ogg Vorbis

```
Copyright (c) 2002, Xiph.org Foundation
Copyright (c) 2009-2016, Adam Gashlin

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

- Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.

- Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

- Neither the name of the Xiph.org Foundation nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION
OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## KJK (`kjk-engine/kjk`), source of `store`, `movie`, `console`, `ragdoll`, the viewer `crash`, `display`, and `setup` modules, the `viewer_fx` `saber_marks` and `body_marks` modules, the way the `viewer_bodies` `dismember` module cuts bodies apart, and the idea and amounts of its `jolt` module

```
MIT License

Copyright (c) 2026 the kjk contributors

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
```

## bevy_ecs (folder `third_party/bevy_ecs`), a part of the Bevy engine

OpenHero carries a copy of the `bevy_ecs` 0.19.1 crate with one change.
`third_party/bevy_ecs/README.md` describes it. Bevy is available under either
the MIT licence or the Apache License 2.0, at the user's choice. The full texts
are in `third_party/bevy_ecs/LICENSE-MIT` and
`third_party/bevy_ecs/LICENSE-APACHE`.

## bevy_mesh (folder `third_party/bevy_mesh`), a part of the Bevy engine

OpenHero carries a copy of the `bevy_mesh` 0.19.1 crate with one change.
`third_party/bevy_mesh/README.md` describes it. Bevy is available under either
the MIT licence or the Apache License 2.0, at the user's choice. The full texts
are in `third_party/bevy_mesh/LICENSE-MIT` and
`third_party/bevy_mesh/LICENSE-APACHE`.

## bevy_pbr (folder `third_party/bevy_pbr`), a part of the Bevy engine

OpenHero carries a copy of the `bevy_pbr` 0.19.1 crate with one fix.
`third_party/bevy_pbr/README.md` describes the fix. Bevy is available under
either the MIT licence or the Apache License 2.0, at the user's choice. The
full texts are in `third_party/bevy_pbr/LICENSE-MIT` and
`third_party/bevy_pbr/LICENSE-APACHE`.

## cpal (folder `third_party/cpal`), used to play sound

OpenHero carries a copy of the `cpal` 0.17.3 crate with a few fixes.
`third_party/cpal/OPENHERO.md` describes them. cpal is available under the
Apache License 2.0. The full text is in `third_party/cpal/LICENSE`.

## wgpu-core (folder `third_party/wgpu-core`), used to draw on the graphics card

OpenHero carries a copy of the `wgpu-core` 29.0.4 crate with a few changes.
`third_party/wgpu-core/README.md` describes them. wgpu-core is available under
either the MIT licence or the Apache License 2.0, at the user's choice. The
full texts are in `third_party/wgpu-core/LICENSE.MIT` and
`third_party/wgpu-core/LICENSE.APACHE`.

## Ruffle (folder `third_party/ruffle`), used to run SWTOR's own interface movies

OpenHero carries a trimmed copy of Ruffle, the open-source Flash Player
emulator, with a few changes of its own. `third_party/ruffle/README.md` names
the upstream commit and lists each change. Ruffle is available under either
the MIT licence or the Apache License 2.0, at the user's choice; OpenHero uses
it under the MIT licence. The full text of both is in
`third_party/ruffle/LICENSE.md`.

```
Copyright (c) 2018-2022 Ruffle LLC <ruffle@ruffle.rs> and Ruffle contributors
(https://github.com/ruffle-rs/ruffle/graphs/contributors)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.
```

## AMD FidelityFX Super Resolution 1.0 (`ffx_fsr1.h`), ported to WGSL in `crates/viewer/src/fsr_easu.wgsl` for the FSR 1.0 upscaler

```
Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:
The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## NVIDIA DLSS (`libnvidia-ngx-dlss.so`), shipped with Linux builds for the DLSS upscaler

The DLSS library (`libnvidia-ngx-dlss.so`) is proprietary software provided by
NVIDIA Corporation under the NVIDIA RTX SDKs License, and it is not licensed
under the MIT License. You may use the library only as part of OpenHero. You
may not reverse engineer, decompile, disassemble, modify, or redistribute it as
a standalone product, and you may not use it in safety-critical applications.
NVIDIA does not sponsor or endorse OpenHero. NVIDIA and NVIDIA DLSS are
trademarks or registered trademarks of NVIDIA Corporation in the United States
and other countries. Linux releases also carry NVIDIA's notices from sections
9.5 and 9.6 of the DLSS programming guide in `NVIDIA_DLSS_NOTICES.txt`. See
`LEGAL.md` for the full end-user terms.

## S.A.B.E.R. lightsaber hilt parts (folder `data/saber-parts`), used by the Lightsaber Workbench

By Joshua Crum (Brisingr / Brisingr42), <https://ko-fi.com/brisingr42>, licensed under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). Simplified and textured for
OpenHero; the changed files are under the same license, not OpenHero's MIT license. The
folder's `LICENSE.txt` lists the original downloads.

## Rust crates and embedded fonts

Compiled binaries statically link third-party Rust crates listed in
`Cargo.lock` (including Bevy, Rapier3D, zstd, and mimalloc) under MIT,
Apache-2.0, BSD, ISC, and Zlib licenses. Compiled binaries also embed two fonts
licensed under the SIL Open Font License 1.1. Fira Mono is bundled through
Bevy's `default_font` feature, and Noto Sans is bundled through Ruffle's
`default_font` feature.
