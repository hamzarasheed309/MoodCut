<!-- replaces-older-releases -->
MoodCut 1.5.0 brings After Effects into the editor: its layer system, 3D lights and shadows, 95 new effects (186 in
all) and the Warp Stabilizer, every one of them a script command an AI app can drive through MCP.

## Download

- **`MoodCut-Setup-x64.exe`**: the installer (recommended). No admin rights needed. FFmpeg is included.
- **`MoodCut-v1.5.0-windows-x64-portable.zip`**: unzip anywhere and run `MoodCutApp.exe`. FFmpeg is in the zip's
  `ffmpeg` folder.
- `moodcut-linux-x64.tar.gz`: the Linux command line and MCP server (FFmpeg from your package manager).
- `SHA256SUMS.txt`: checksums of every file.

Windows may show "Windows protected your PC" because the files aren't code-signed yet: choose **More info → Run
anyway**.

## The After Effects layer system

- **Layer comps** (`comp new ... layers`, or `comp set layers=1`): one layer per track, every new layer stacks on top.
- A **Layers panel** (Motion workspace) like the After Effects timeline: the AV switches and layer switches (solo,
  lock, shy, fx, motion blur, 3D, Preserve Underlying Transparency, guide), plus blend mode, track matte and parent on
  every row. Twirl down Transform and Material Options to get stopwatches and keyframes. Drag to reorder, or use
  Ctrl+] and Ctrl+[.
- A locked layer refuses edits. The `layer` command lists the stack, reorders it and sets the switches.
- **Pick whip and expression links**: `link t3 rot to=l1.rot`, plus expression controls (slider, angle, checkbox,
  color, point, dropdown, layer).

## 3D motion graphics

- **Light layers**: spot, point, parallel and ambient, with cones, falloff and ray-traced soft shadows. Ready-made
  rigs: `light rig=studio|dramatic|soft|sun`.
- **Material options** on every 3D layer: ambient, diffuse, specular, shininess, metal, casts and accepts shadows, and
  light transmission.
- **Extruded** text, shapes and solids, 3D parenting, camera rigs, **depth of field** with rack focus, and auto-orient
  (along the path or toward the camera).

## 95 new effects

- **Generators**: particles, rain, snow, bubbles, star bursts, lightning, beams, light rays, light sweeps, cell
  patterns, radio waves, circles, numbers and timecode. Write-on strokes and Vegas along masks.
- **Distort**: puppet pins, sphere and cylinder wraps, page turns, warp styles, spherize, magnify, displacement maps,
  split, tiler and flo motion.
- Color, channel, keying (color range, extract, linear color key), noise, blur, stylize, perspective, transition and
  time effects from After Effects, plus layer styles (inner glow, satin). The Effects panel groups them all by
  category.
- **Text**: range and wiggly selectors, a decode (scramble) animator, and text on a path.
- **Shapes**: path operators (round corners, pucker & bloat, twist, zig zag, wiggle paths, offset paths).

## Warp Stabilizer

- `stabilize c1 smooth=50`, or the Warp Stabilizer section of the Tracker panel. The whole frame is tracked and outliers
  are rejected. Choose a smoothed or locked camera path, the Position, Similarity or Perspective method, and crop,
  auto-scale or edge-fill framing. The analysis is saved with the project.

## AI apps

- New guides: `help layers` and `help mograph`. The `3d`, `tracking`, `expr`, `text` and `shapes` guides are updated.
  There are two new motion graphics recipes.
- Not in this release, and the guides say so: 3D model import, Roto Brush, Content-Aware Fill, Liquify and audio
  spectrum.
