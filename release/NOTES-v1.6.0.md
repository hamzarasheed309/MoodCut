<!-- replaces-older-releases -->
MoodCut 1.6.0 builds the effects you see in today's videos out of MoodCut's own layers and effects, with no HTML
needed. It also adds After Effects compositions and fills in most of the rest of After Effects' effects menu. An AI
can use all of it through MCP, and the help teaches it how to combine the pieces.

## Download

- **`MoodCut-Setup-x64.exe`**: the installer (recommended). No admin rights needed. FFmpeg is included.
- **`MoodCut-v1.6.0-windows-x64-portable.zip`**: unzip anywhere and run `MoodCutApp.exe`. FFmpeg is in the zip's
  `ffmpeg` folder.
- `moodcut-linux-x64.tar.gz`: the Linux command line and MCP server (FFmpeg from your package manager).
- `SHA256SUMS.txt`: checksums of every file.

Windows may show "Windows protected your PC" because the files aren't code-signed yet: choose **More info → Run
anyway**.

## Effects in one line: `vfx`

52 named effects, each built from ordinary layers, effects and keyframes, so every value stays editable:

- **Hits and transitions** on a cut or a beat: glitch, flash, zoom, whip pan, spin, light leak, film burn. Some work
  on a layer: ink reveal, shatter, dust disintegration, blur reveal.
- **Type**: neon, chrome, glitch, hologram, fire, liquid, marker scribble, and an extruded 3D title with lights and
  an orbiting camera.
- **Looks**: film, VHS, CRT, dreamy, cyberpunk, noir, comic, thermal, night vision, X-ray, duotone, risograph,
  kaleidoscope, camera shake, spotlight, frosted glass card.
- **Backgrounds and elements**: synthwave grid, mesh gradient, starfield, hyperspace, embers, bokeh, snow, rain,
  god rays, energy orb, lightning, sci-fi HUD, anime speed lines, liquid blobs, caustics, 2.5D push-in, and a music
  visualizer that pulses a logo on the bass.

They're in the new **vfx** tab of Effects & Presets. For AI apps, `help vfx` explains how each one is made and the
rules behind combining them: layer stacking, blend modes, mattes, precomps, timing, audio links and layer maps. The
AI is now told to build effects this way first, and to use HTML graphics only for what layers can't do.

## Compositions like After Effects

- **Collapse Transformations** (☀ in the Layers panel): a precomp's layers draw straight into the parent comp, so
  they stay sharp at any scale, aren't cropped, and their blend modes reach the layers below.
- **Essential Properties**: publish a precomp's text, colors or effect values (`comp expose s2 t1.text as=Title`, or
  right-click a property's name in the Inspector). Each copy then sets its own values in the Inspector or with
  `set c9 Title='Hello'`. One precomp becomes a reusable template.
- **Pre-compose** can now leave a clip's attributes on the new layer, or keep the comp's whole length.
- Precomp layers can be reversed, frozen or stepped at their own frame rate.
- New comp commands: list, tree (the Flowchart), trim to work area, and open a precomp's source.

## The rest of the effects menu (260 effects)

- **Simulation**: Shatter, Card Dance, Caustics, Wave World, Pixel Polly, Scatterize, Ball Action, Drizzle, Hair,
  Mr. Mercury, Foam.
- **Distort**: Liquify (push, twirl, pucker, bloat, turbulence, shift, reflect strokes), Mesh Warp, Bezier Warp,
  Bend It, Bender, Blobbylize, Griddler, Ripple Pulse, Slant, Smear, Rolling Shutter Repair, Detail-preserving
  Upscale.
- **Channel and color**: Blend, Calculations, Channel Combiner, Compound Arithmetic, Set Matte, CC Composite, Color
  Neutralizer, Color Offset, Kernel, Color Balance (HLS), Color Link, Color Stabilizer, Overbrights, Compander.
- **Generate**: Audio Spectrum and Audio Waveform, Ellipse, Eyedropper Fill, Fractal (Mandelbrot, Julia), Paint
  Bucket, Scribble, Write-on, Glue Gun, Threads.
- **Keying and cleanup**:
  - Content-Aware Fill inside a mask you can track.
  - A Roto Brush driven by sample strokes.
  - Simple Wire Removal, Refine Matte, Color Difference Key, Difference Matte, Match Grain.
- **Other**: Basic 3D, Environment, Burn Film, Color Emboss, Mr. Smoothie, RepeTile, Texturize. Transitions: Glass
  Wipe, Radial Scale Wipe, Scale Wipe, Twister, WarpoMatic.
- **Time**: Timewarp, Time Displacement.
- **360 video**: VR Converter (reframe 360 shots), Rotate Sphere, Plane to Sphere.
- **Layer maps**: effects that take a layer in After Effects can now read another layer of the comp as a map
  (`map=c7`). This covers Displacement Map, Gradient Wipe (Image Wipe), Compound Blur, Glass, Card Dance, Caustics,
  Texturize, Time Displacement and others.
- **Sound-driven motion**: `audiokeys` (Convert Audio to Keyframes) makes a null whose sliders follow the bass,
  mids, treble and level. Link any property to those sliders.

## Not included

- No 3D model import (OBJ, GLB).
- Roto Brush and Content-Aware Fill aren't Adobe's AI versions. They work well on clean backgrounds and small
  objects, not on hair against busy scenes or large moving objects.
- No effects for multipass EXR renders.
