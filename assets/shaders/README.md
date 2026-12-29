# Bundled upscaling shaders

Third-party mpv user shaders. Licences below are the ones stated at the top of each file, which can differ from the label of the upstream repository. Every file is byte-identical to upstream except `adaptive-sharpen.glsl`.

| File | Source | Version | Licence |
| --- | --- | --- | --- |
| `Anime4K_Clamp_Highlights.glsl` | [bloc97/Anime4K](https://github.com/bloc97/Anime4K) | release v4.0.1 (`Anime4K_v4.0.zip`) | MIT |
| `Anime4K_Restore_CNN_M.glsl` | bloc97/Anime4K | release v4.0.1 | MIT |
| `Anime4K_Restore_CNN_VL.glsl` | bloc97/Anime4K | release v4.0.1 | MIT |
| `Anime4K_Upscale_CNN_x2_S.glsl` | bloc97/Anime4K | release v4.0.1 | MIT |
| `Anime4K_Upscale_CNN_x2_M.glsl` | bloc97/Anime4K | release v4.0.1 | MIT |
| `Anime4K_Upscale_CNN_x2_VL.glsl` | bloc97/Anime4K | release v4.0.1 | MIT |
| `Anime4K_AutoDownscalePre_x2.glsl` | bloc97/Anime4K | release v4.0.1 | Unlicense (public domain) |
| `Anime4K_AutoDownscalePre_x4.glsl` | bloc97/Anime4K | release v4.0.1 | Unlicense (public domain) |
| `FSRCNNX_x2_8-0-4-1.glsl` | [igv/FSRCNN-TensorFlow](https://github.com/igv/FSRCNN-TensorFlow) | release 1.1 | LGPL-3.0-or-later |
| `FSRCNNX_x2_16-0-4-1.glsl` | igv/FSRCNN-TensorFlow | release 1.1 | LGPL-3.0-or-later |
| `ravu-lite-ar-r3.hook` | [bjin/mpv-prescalers](https://github.com/bjin/mpv-prescalers), `gather/` | commit `b3f0a59d68f33b7162051ea5970a5169558f0ea2` | LGPL-3.0-or-later |
| `ravu-zoom-ar-r3.hook` | bjin/mpv-prescalers, `compute/` | commit `b3f0a59d68f33b7162051ea5970a5169558f0ea2` | LGPL-3.0-or-later |
| `KrigBilateral.glsl` | [igv's gist](https://gist.github.com/igv/a015fc885d5c22e6891820ad89555637), by Shiandow | revision `038064821c5f768dfc6c00261535018d5932cdd5` | LGPL-3.0-or-later |
| `adaptive-sharpen.glsl` (modified) | [igv's gist](https://gist.github.com/igv/8a77e4eb8276753b54bb94c1c50c317e), by bacondither | revision `572f59099cd0e3eb5e321a6da0a3d90a7382e2dc` | BSD-2-Clause |

Of upstream's variants, on D3D11 with `gpu-next` and measured on an RTX 4090, the `gather/` one of RAVU lite took half the GPU time of the `compute/` one, and the `compute/` one of RAVU zoom was about a fifth faster than the `gather/` one.

## Change to `adaptive-sharpen.glsl`

`#define curve_height` became a `//!PARAM` of the same name and default (1.0), so the strength can be set through `glsl-shader-opts` while playing. The file says so in its header.

## Licence texts

- MIT (Anime4K): `LICENSE.Anime4K.txt`
- LGPL-3.0: `LGPL-3.0.txt`, which adds to `GPL-3.0.txt`
- BSD-2-Clause and Unlicense: in full at the top of the files concerned
