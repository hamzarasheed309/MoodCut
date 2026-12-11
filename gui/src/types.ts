// Mirrors the Rust project model (crates/moodcut/src/model/project.rs).

export type Val = number | [number, number] | string | boolean;
export type Key = [number, Val, string?];
export type AnimObj = { v?: Val; k?: Key[]; x?: string; loop?: string };
export type Anim = Val | AnimObj;
export type Props = Record<string, Anim>;

export interface Effect {
  id: string;
  kind: string;
  on?: boolean;
  props?: Props;
}

export interface Transition {
  kind: string;
  dur: number;
  props?: Record<string, Val>;
}

export type ItemKind = "clip" | "text" | "shape" | "solid" | "adjust" | "comp" | "null" | "camera" | "light";

export interface Item {
  id: string;
  kind: ItemKind;
  name?: string;
  src?: string;
  start: number;
  dur: number;
  in?: number;
  text?: string;
  props?: Props;
  fx?: Effect[];
  afx?: Effect[];
  masks?: Effect[];
  shapes?: Effect[];
  anims?: Effect[];
  tin?: Transition;
  tout?: Transition;
  parent?: string;
  matte?: { src: string; mode: string };
  off?: boolean;
  /** linked shared grade */
  grade?: string;
}

export interface Track {
  id: string;
  kind: "video" | "audio";
  name?: string;
  items: Item[];
  hidden?: boolean;
  locked?: boolean;
  muted?: boolean;
  solo?: boolean;
  vol?: number;
  pan?: number;
  duck?: { by: string; amount: number };
  afx?: Effect[];
  /** bus this track feeds (none: the master) */
  out?: string;
  sends?: Send[];
}

export interface Send {
  to: string;
  db: number;
  pre?: boolean;
}

export interface Bus {
  id: string;
  name?: string;
  vol?: number;
  pan?: number;
  muted?: boolean;
  afx?: Effect[];
  out?: string;
  sends?: Send[];
  duck?: { by: string; amount: number };
}

export interface Marker {
  t: number;
  name: string;
  color?: string;
  dur?: number;
  note?: string;
}

export interface Comp {
  id: string;
  name: string;
  w: number;
  h: number;
  fps: number;
  dur?: number;
  bg: string;
  tracks: Track[];
  markers?: Marker[];
  master?: { vol?: number; lufs?: number; limiter?: boolean; truepeak?: boolean; afx?: Effect[] };
  buses?: Bus[];
  /** work area (sequence in/out), seconds */
  work?: [number, number];
  /** an After Effects comp: every layer on its own track, new layers on top */
  layers?: boolean;
  /** Essential Properties: layer properties every nested instance sets on its own */
  exposed?: { name: string; item: string; sub?: string; prop: string }[];
}

export interface Media {
  id: string;
  path: string;
  name: string;
  kind: "video" | "audio" | "image" | "svg";
  dur: number;
  w: number;
  h: number;
  fps: number;
  has_video: boolean;
  has_audio: boolean;
  alpha?: boolean;
  /** a rendered HTML graphic (its source is fetched with GET /api/graphic) */
  gfx?: {
    html: string;
    w: number;
    h: number;
    fps: number;
    dur: number;
    alpha: boolean;
    vars?: Record<string, string>;
    /** stills: the animation time captured */
    at?: number;
    brand?: string;
    /** rendered with an older brand kit */
    stale?: boolean;
  };
  tags?: string[];
  note?: string;
  /** ffprobe transfer/primaries */
  color?: string;
}

export interface Project {
  v: number;
  name: string;
  main: string;
  media: Media[];
  comps: Comp[];
  brand?: Brand;
  /** shared grades: name -> color effects */
  grades?: Record<string, Effect[]>;
  /** reference stills */
  stills?: Record<string, { item: string; t: number }>;
  /** 3D camera solves: camera layer id -> the clip it was solved from and the layers attached to its points */
  camsolves?: Record<string, CamSolve>;
}

export interface CamSolve {
  clip: string;
  media: string;
  opts?: Record<string, string>;
  ground?: number[] | null;
  scale?: number | null;
  attached?: { item: string; pts: number[]; face: string; size: number }[];
}

export interface PDef {
  name: string;
  type: "num" | "vec2" | "color" | "str" | "bool" | string[];
  def: Val;
  min: number | null;
  max: number | null;
  anim: boolean;
  desc: string;
  /** shown instead of the name (Essential Properties) */
  label?: string;
}

export interface FxDef {
  name: string;
  cat?: string;
  desc: string;
  ff?: boolean;
  /** can sit in a color node (takes a window/qualifier key and mix) */
  node?: boolean;
  params: PDef[];
}

/** A one-line native effect build (vfx). */
export interface VfxDef {
  name: string;
  group: string;
  desc: string;
  params: string;
  how: string;
  needs: "layer" | "optional" | "none";
}

export interface Catalog {
  vfx?: VfxDef[];
  effects: FxDef[];
  audio_effects: FxDef[];
  transitions: FxDef[];
  anims: { name: string; desc: string }[];
  text_anims: { name: string; desc: string }[];
  templates: { name: string; params: string; desc: string }[];
  presets: { name: string; desc: string }[];
  colors: { name: string; desc: string }[];
  props: Record<string, PDef[]>;
  shape_kinds: { name: string; params: PDef[] }[];
  scopes: string[];
  sfx: { name: string; desc: string; dur: number; sync: number; vol: number }[];
  brands: { name: string; use: string; font: string; weight: string; primary: string; accent: string; text: string; dark: string }[];
}

export interface Brand {
  font?: string;
  weight?: string;
  primary?: string;
  accent?: string;
  text?: string;
  dark?: string;
}

/** On-screen layer geometry from /api/layer (comp px). */
export interface LayerGeom {
  quad: [number, number][];
  anchor: [number, number];
}

export interface LogEntry {
  rev: number;
  source: string;
  script: string;
  result: string;
  ok: boolean;
}

export interface Job {
  id: string;
  state: "running" | "done" | "error";
  pct?: number;
  frames?: string;
  eta_s?: number;
  preset: string;
  out: string;
  error?: string;
  bytes?: number;
  secs?: number;
  render_fps?: number;
  /** set on caption / chapter / XML / EDL exports */
  note?: string;
  /** while running: "rendering", or e.g. that the GPU encoder failed and the CPU took over */
  stage?: string;
  cancelling?: boolean;
}
