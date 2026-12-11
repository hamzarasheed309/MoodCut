// Layers: After Effects' Timeline panel. One row per layer, top of the stack first (#1), with the AV
// switches (video, solo, lock, shy), the layer switches (fx, motion blur, 3D, preserve transparency,
// guide), blend mode, track matte and parent, each layer's in/out bar over the comp's time, and
// twirl-downs with the Transform, Material Options and Effects properties, their stopwatches and
// keyframes. Everything it does is a MoodCut Script line (`layer`, `set`, `kf`, `parent`, `matte`),
// so it is undoable and the AI sees it.
import { signal } from "@preact/signals";
import { useRef, useState } from "preact/hooks";
import { catalog, comp, mediaById, playhead, project, run, selection, setPlayhead } from "../store";
import type { Anim, Comp, Item, PDef, Track, Val } from "../types";
import { compDuration, fmtNum, fmtTC, isAnimated, itemLabel, keyTimes, kindColor, LABEL_COLORS, staticVal, valToScript } from "../util";
import { NumField } from "./Controls";

const hideShy = signal(false);
const open = signal<Record<string, boolean>>({});

const BLENDS = ["normal", "add", "screen", "multiply", "overlay", "softlight", "hardlight", "colordodge", "colorburn", "lighten", "darken", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "linearburn", "lineardodge", "vividlight", "linearlight", "pinlight", "hardmix", "subtract", "divide", "dissolve", "stencilalpha", "stencilluma", "silhouettealpha", "silhouetteluma"];
const MATTES = ["none", "alpha", "alphainv", "luma", "lumainv"];
const TRANSFORM = ["anchor", "pos", "z", "scale", "rx", "ry", "rot", "opacity"];
const TRANSFORM_LABELS: Record<string, string> = { anchor: "Anchor Point", pos: "Position", z: "Z Position", scale: "Scale", rx: "X Rotation", ry: "Y Rotation", rot: "Z Rotation", opacity: "Opacity" };
const MATERIAL = ["castShadows", "acceptShadows", "acceptLights", "ambient", "diffuse", "specular", "shininess", "metal", "lightTrans", "extrude", "extrudeColor"];

/** The comp's layers, top of the stack first. */
export function layerStack(c: Comp): { item: Item; track: Track }[] {
  const out: { item: Item; track: Track }[] = [];
  const vids = c.tracks.filter((t) => t.kind === "video").sort((a, b) => Number(b.id.slice(1)) - Number(a.id.slice(1)));
  for (const t of vids) {
    const items = [...t.items].sort((a, b) => b.start - a.start);
    for (const it of items) out.push({ item: it, track: t });
  }
  return out;
}

const flag = (it: Item, k: string, def = false) => {
  const v = staticVal(it.props?.[k]);
  return v === undefined ? def : !!v;
};

function is3d(it: Item): boolean {
  if (flag(it, "3d")) return true;
  return ["rx", "ry", "z"].some((k) => {
    const a = it.props?.[k];
    return isAnimated(a) || (typeof staticVal(a) === "number" && Math.abs(staticVal(a) as number) > 1e-9);
  });
}

function propDef(kind: string, name: string): PDef | undefined {
  const cat = catalog.value;
  if (!cat) return undefined;
  const own = (cat.props as any)[kind] as PDef[] | undefined;
  return (own || []).find((p) => p.name === name) || cat.props.layer.find((p) => p.name === name);
}

/** A switch button: on/off, writing `layer <id> k=v`. */
function Sw({ on, label, title, onToggle, dim }: { on: boolean; label: string; title: string; onToggle: () => void; dim?: boolean }) {
  return (
    <button class={"ae-sw" + (on ? " on" : "") + (dim ? " dim" : "")} title={title} onClick={(e) => (e.stopPropagation(), onToggle())}>
      {label}
    </button>
  );
}

/** The time area of a row: the layer's bar (or a property's keyframes) over the comp's length. */
function TimeBar({ dur, item, keys, color }: { dur: number; item: Item; keys?: number[]; color?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const pct = (t: number) => `${Math.max(0, Math.min(100, (t / Math.max(dur, 1e-6)) * 100))}%`;
  const seek = (e: MouseEvent) => {
    const r = ref.current?.getBoundingClientRect();
    if (r) setPlayhead(((e.clientX - r.left) / r.width) * dur);
  };
  return (
    <div class="ae-time" ref={ref} onMouseDown={seek}>
      {keys ? (
        keys.map((k) => <span key={k} class="ae-key" style={{ left: pct(item.start + k) }} title={`${fmtNum(item.start + k, 3)}s`} />)
      ) : (
        <span class="ae-bar" style={{ left: pct(item.start), width: `calc(${pct(item.start + item.dur)} - ${pct(item.start)})`, background: color }} />
      )}
      <span class="ae-ph" style={{ left: pct(playhead.value) }} />
    </div>
  );
}

/** One property row in a twirl-down: stopwatch, value, keyframes. */
function PropLine({ it, name, label, dur }: { it: Item; name: string; label: string; dur: number }) {
  const p = propDef(it.kind, name);
  if (!p) return null;
  const a: Anim | undefined = it.props?.[name];
  const animated = isAnimated(a);
  const v: Val = staticVal(a) ?? p.def;
  const set = (s: string) => {
    if (animated && p.anim) {
      const t = Math.max(0, Math.min(it.dur, playhead.value - it.start));
      run(`kf+ ${it.id} ${name} ${fmtNum(t, 4)}:${s}`, true);
    } else run(`set ${it.id} ${name}=${s}`, true);
  };
  const stopwatch = () => {
    if (animated) run(`kf- ${it.id} ${name}`, true);
    else {
      const t = Math.max(0, Math.min(it.dur, playhead.value - it.start));
      run(`kf+ ${it.id} ${name} ${fmtNum(t, 4)}:${valToScript(v)}`, true);
    }
  };
  let ctl;
  if (Array.isArray(p.type)) {
    ctl = (
      <select value={String(v)} onChange={(e) => set((e.target as HTMLSelectElement).value)}>
        {p.type.map((o) => (
          <option key={o}>{o}</option>
        ))}
      </select>
    );
  } else if (p.type === "bool") {
    ctl = <input type="checkbox" checked={!!v} onChange={(e) => set((e.target as HTMLInputElement).checked ? "1" : "0")} />;
  } else if (p.type === "vec2") {
    const [x, y] = Array.isArray(v) ? v : [Number(v) || 0, Number(v) || 0];
    const k = name === "scale" ? 100 : 1;
    ctl = (
      <>
        <NumField value={x * k} step={name === "anchor" ? 0.01 : 1} onCommit={(nx) => set(`${fmtNum(nx / k, 4)},${fmtNum(y, 4)}`)} />
        <NumField value={y * k} step={name === "anchor" ? 0.01 : 1} onCommit={(ny) => set(`${fmtNum(x, 4)},${fmtNum(ny / k, 4)}`)} />
        {name === "scale" && <span class="ae-unit">%</span>}
      </>
    );
  } else if (p.type === "color") {
    const hex = typeof v === "string" ? v : "#000000";
    ctl = <input type="color" value={hex.slice(0, 7)} onChange={(e) => set((e.target as HTMLInputElement).value)} />;
  } else {
    const k = name === "opacity" ? 100 : 1;
    ctl = (
      <>
        <NumField value={(Number(v) || 0) * k} step={name.startsWith("r") ? 0.5 : 1} onCommit={(n) => set(fmtNum(n / k, 4))} />
        {name === "opacity" && <span class="ae-unit">%</span>}
      </>
    );
  }
  return (
    <div class="ae-row ae-prop" title={p.desc}>
      <div class="ae-left">
        <span class="ae-indent" />
        {p.anim ? (
          <button class={"ae-watch" + (animated ? " on" : "")} title={animated ? "Animated: click to remove the keyframes" : "Stopwatch: key it at the playhead"} onClick={stopwatch}>
            ⏱
          </button>
        ) : (
          <span class="ae-watch-pad" />
        )}
        <span class="ae-pname">{label}</span>
        <span class="ae-pval">{ctl}</span>
      </div>
      <TimeBar dur={dur} item={it} keys={keyTimes(a)} />
    </div>
  );
}

function LayerRow({ n, it, track, above, all, dur, dragging, setDragging }: { n: number; it: Item; track: Track; above: Item | null; all: Item[]; dur: number; dragging: string | null; setDragging: (s: string | null) => void }) {
  const c = comp.value!;
  const sel = selection.value.includes(it.id);
  const expanded = !!open.value[it.id];
  const media = it.src ? mediaById.value.get(it.src) : undefined;
  const name = itemLabel(it, it.kind === "comp" ? project.value?.comps.find((x) => x.id === it.src)?.name : media?.name);
  const label = staticVal(it.props?.label) as string | undefined;
  const lc = label && label !== "none" ? LABEL_COLORS[label] : kindColor(it.kind, "video");
  const toggle = (k: string, def = false) => run(`layer ${it.id} ${k}=${flag(it, k, def) ? 0 : 1}`, true);
  const visual = !["camera", "light", "null"].includes(it.kind);
  const select = (e: MouseEvent) => {
    if (e.shiftKey || e.ctrlKey || e.metaKey) selection.value = sel ? selection.value.filter((x) => x !== it.id) : [...selection.value, it.id];
    else selection.value = [it.id];
  };
  const parentOpts = all.filter((x) => x.id !== it.id);
  const blend = (staticVal(it.props?.blend) as string) || "normal";
  const matteMode = it.matte ? it.matte.mode : "none";
  return (
    <>
      <div
        class={"ae-row ae-layer" + (sel ? " sel" : "") + (it.off ? " off" : "") + (dragging === it.id ? " dragging" : "")}
        onMouseDown={select}
        draggable={!!c.layers}
        onDragStart={(e) => {
          setDragging(it.id);
          e.dataTransfer?.setData("text/plain", it.id);
        }}
        onDragEnd={() => setDragging(null)}
        onDragOver={(e) => c.layers && e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          const id = e.dataTransfer?.getData("text/plain");
          setDragging(null);
          if (id && id !== it.id) run(`layer ${id} to=${n}`);
        }}
      >
        <div class="ae-left">
          <Sw on={!it.off} label="👁" title="Video (eye): show or hide the layer" onToggle={() => run(`set ${it.id} off=${it.off ? 0 : 1}`, true)} />
          <Sw on={flag(it, "solo")} label="●" title="Solo: while any layer is soloed only soloed layers show" onToggle={() => toggle("solo")} />
          <Sw on={flag(it, "lock")} label="🔒" title="Lock: the layer refuses edits" onToggle={() => toggle("lock")} />
          <span class="ae-label" style={{ background: lc }} title={label ? `Label: ${label}` : it.kind} />
          <button class="ae-twirl" title="Show properties" onClick={(e) => (e.stopPropagation(), (open.value = { ...open.value, [it.id]: !expanded }))}>
            {expanded ? "▾" : "▸"}
          </button>
          <span class="ae-num">{n}</span>
          <span class="ae-name" title={`${it.id} · ${it.kind} · ${track.id}`}>
            <span class="ae-kind">{it.kind === "light" ? "💡" : it.kind === "camera" ? "🎥" : it.kind === "null" ? "◻" : it.kind === "text" ? "T" : it.kind === "shape" ? "★" : it.kind === "solid" ? "■" : it.kind === "adjust" ? "◐" : it.kind === "comp" ? "▣" : "▶"}</span>
            {name}
          </span>
          <span class="ae-switches">
            <Sw on={flag(it, "shy")} label="⛄" title="Shy: hidden from this list when Hide Shy Layers is on" onToggle={() => toggle("shy")} dim />
            {it.kind === "comp" && <Sw on={flag(it, "collapse")} label="☀" title="Collapse Transformations: the precomp's layers draw straight into this comp (sharp at any scale, not cropped, their blend modes reach the layers below)" onToggle={() => run(`set ${it.id} collapse=${flag(it, "collapse") ? 0 : 1}`, true)} />}
            {visual && <Sw on={flag(it, "effects", true)} label="fx" title="Effects switch: turn all of the layer's effects off or on" onToggle={() => toggle("effects", true)} />}
            {visual && <Sw on={flag(it, "mblur")} label="◔" title="Motion blur" onToggle={() => toggle("mblur")} />}
            {visual && <Sw on={is3d(it)} label="3D" title="3D layer: seen through cameras, lit by lights" onToggle={() => run(`layer ${it.id} 3d=${is3d(it) ? 0 : 1}`, true)} />}
            {visual && <Sw on={flag(it, "preserve")} label="T" title="Preserve Underlying Transparency: show only where the layers below are" onToggle={() => toggle("preserve")} />}
            {visual && <Sw on={flag(it, "guide")} label="G" title="Guide layer: shows in previews, never in renders" onToggle={() => toggle("guide")} />}
          </span>
          {visual ? (
            <select class="ae-mode" value={blend} title="Blend mode" onMouseDown={(e) => e.stopPropagation()} onChange={(e) => run(`set ${it.id} blend=${(e.target as HTMLSelectElement).value}`, true)}>
              {BLENDS.map((b) => (
                <option key={b}>{b}</option>
              ))}
            </select>
          ) : (
            <span class="ae-mode" />
          )}
          {visual && above ? (
            <select
              class="ae-matte"
              value={it.matte && it.matte.src === above.id ? matteMode : "none"}
              title={`Track matte: use the layer above (#${n - 1} ${above.id}) as this layer's matte`}
              onMouseDown={(e) => e.stopPropagation()}
              onChange={(e) => {
                const m = (e.target as HTMLSelectElement).value;
                run(m === "none" ? `matte ${it.id} none` : `matte ${it.id} ${above.id} ${m}`, true);
              }}
            >
              {MATTES.map((m) => (
                <option key={m} value={m}>
                  {m === "none" ? "No matte" : m}
                </option>
              ))}
            </select>
          ) : (
            <span class="ae-matte" />
          )}
          <select class="ae-parent" value={it.parent || ""} title="Parent (pick whip)" onMouseDown={(e) => e.stopPropagation()} onChange={(e) => run(`parent ${it.id} ${(e.target as HTMLSelectElement).value || "none"}`, true)}>
            <option value="">None</option>
            {parentOpts.map((x) => (
              <option key={x.id} value={x.id}>
                {x.id} {x.name ? `(${x.name})` : ""}
              </option>
            ))}
          </select>
        </div>
        <TimeBar dur={dur} item={it} color={lc} />
      </div>
      {expanded && (
        <>
          <div class="ae-row ae-group">
            <div class="ae-left">
              <span class="ae-indent" />
              Transform
            </div>
            <div class="ae-time" />
          </div>
          {TRANSFORM.filter((k) => (k === "z" || k === "rx" || k === "ry" ? is3d(it) : true)).map((k) => (
            <PropLine key={k} it={it} name={k} label={TRANSFORM_LABELS[k]} dur={dur} />
          ))}
          {it.kind === "camera" && ["zoom", "poi", "dof", "focus", "aperture", "blurLevel"].map((k) => <PropLine key={k} it={it} name={k} label={k} dur={dur} />)}
          {it.kind === "light" && ["type", "intensity", "color", "cone", "feather", "shadows", "darkness", "diffusion", "poi"].map((k) => <PropLine key={k} it={it} name={k} label={k} dur={dur} />)}
          {is3d(it) && visual && (
            <>
              <div class="ae-row ae-group">
                <div class="ae-left">
                  <span class="ae-indent" />
                  Material Options
                </div>
                <div class="ae-time" />
              </div>
              {MATERIAL.map((k) => (
                <PropLine key={k} it={it} name={k} label={k} dur={dur} />
              ))}
            </>
          )}
          {(it.fx || []).length > 0 && (
            <div class="ae-row ae-group">
              <div class="ae-left">
                <span class="ae-indent" />
                Effects:{" "}
                {(it.fx || []).map((e) => (
                  <button key={e.id} class={"ae-fx" + (e.on === false ? " off" : "")} title={`${it.id}.${e.id}: click to turn ${e.on === false ? "on" : "off"}`} onClick={() => run(`fx ${it.id}.${e.id} ${e.on === false ? "on" : "off"}`, true)}>
                    {e.kind}
                  </button>
                ))}
              </div>
              <div class="ae-time" />
            </div>
          )}
        </>
      )}
    </>
  );
}

const NEW_LAYERS: { name: string; cmd: (t: string) => string; title: string }[] = [
  { name: "Text", cmd: (t) => `text 'Text' at=${t} dur=5`, title: "New text layer" },
  { name: "Solid", cmd: (t) => `solid #3d6fd6 at=${t} dur=5`, title: "New solid (comp size)" },
  { name: "Shape", cmd: (t) => `shape rect w=400 h=240 fill=#e76c33 at=${t} dur=5`, title: "New shape layer" },
  { name: "Null", cmd: (t) => `null at=${t} dur=5`, title: "New null object (a parent for others)" },
  { name: "Camera", cmd: (t) => `camera at=${t} dur=5`, title: "New camera (sees 3D layers)" },
  { name: "Light", cmd: (t) => `light at=${t} dur=5`, title: "New spot light (lights 3D layers)" },
  { name: "Light rig", cmd: (t) => `light rig=studio at=${t} dur=5`, title: "Key light with soft shadows, fill and ambient" },
  { name: "Adjustment", cmd: (t) => `adjust at=${t} dur=5`, title: "New adjustment layer: its effects apply to everything below" },
];

export function LayersPanel() {
  const c = comp.value;
  const [dragging, setDragging] = useState<string | null>(null);
  if (!c) return <div class="empty">No composition.</div>;
  const dur = Math.max(compDuration(c), 1);
  const stack = layerStack(c);
  const shown = stack.filter(({ item }) => !(hideShy.value && flag(item, "shy")));
  const all = stack.map((s) => s.item);
  const sel = selection.value.filter((id) => all.some((x) => x.id === id));
  const at = fmtNum(playhead.value, 3);
  const key = (e: KeyboardEvent) => {
    if (!(e.ctrlKey || e.metaKey) || !sel.length) return;
    // After Effects: Ctrl+] forward, Ctrl+[ backward, Ctrl+Shift+] to front, Ctrl+Shift+[ to back
    const dir = e.key === "]" || e.key === "}" ? (e.shiftKey ? "front" : "up") : e.key === "[" || e.key === "{" ? (e.shiftKey ? "back" : "down") : null;
    if (dir) {
      e.preventDefault();
      run(`layer ${sel.join(",")} ${dir}`);
    }
  };
  return (
    <div class="ae-panel" tabIndex={0} onKeyDown={key}>
      <div class="ae-toolbar">
        <span class="tl-tc">{fmtTC(playhead.value, c.fps)}</span>
        <span class="ae-compname" title={c.id}>
          {c.name}
        </span>
        {c.layers ? (
          <span class="badge" title="An After Effects comp: every new layer goes on its own track on top">
            Layer comp
          </span>
        ) : (
          <button class="btn sm" title="Make this an After Effects comp: every layer on its own track, new layers on top (comp set layers=1)" onClick={() => run(`comp set ${c.id} layers=1`)}>
            Make layer comp
          </button>
        )}
        <span class="sep" />
        <select
          class="ae-new"
          value=""
          title="New layer at the playhead"
          onChange={(e) => {
            const v = (e.target as HTMLSelectElement).value;
            const l = NEW_LAYERS.find((x) => x.name === v);
            if (l) run(l.cmd(at));
            (e.target as HTMLSelectElement).value = "";
          }}
        >
          <option value="">+ New layer</option>
          {NEW_LAYERS.map((l) => (
            <option key={l.name} value={l.name} title={l.title}>
              {l.name}
            </option>
          ))}
        </select>
        <button class="btn sm" disabled={!sel.length} title="Bring Layer Forward (Ctrl+])" onClick={() => run(`layer ${sel.join(",")} up`)}>
          ↑
        </button>
        <button class="btn sm" disabled={!sel.length} title="Send Layer Backward (Ctrl+[)" onClick={() => run(`layer ${sel.join(",")} down`)}>
          ↓
        </button>
        <button class="btn sm ghost" disabled={!sel.length} title="Bring Layer to Front (Ctrl+Shift+])" onClick={() => run(`layer ${sel.join(",")} front`)}>
          ⤒
        </button>
        <button class="btn sm ghost" disabled={!sel.length} title="Send Layer to Back (Ctrl+Shift+[)" onClick={() => run(`layer ${sel.join(",")} back`)}>
          ⤓
        </button>
        <span style={{ flex: 1 }} />
        <label class="ae-check" title="Hide Shy Layers">
          <input type="checkbox" checked={hideShy.value} onChange={(e) => (hideShy.value = (e.target as HTMLInputElement).checked)} /> Hide shy
        </label>
        <span style={{ color: "var(--faint)", fontSize: "12px" }}>
          {stack.length} layers{stack.length !== shown.length ? ` · ${stack.length - shown.length} shy` : ""}
        </span>
      </div>
      <div class="ae-head ae-row">
        <div class="ae-left">
          <span class="ae-hcell" style={{ width: "66px" }} title="Video, solo, lock">
            👁 ● 🔒
          </span>
          <span class="ae-hcell" style={{ width: "40px" }}>
            #
          </span>
          <span class="ae-hcell ae-name">Layer name</span>
          <span class="ae-hcell ae-switches">Switches</span>
          <span class="ae-hcell ae-mode">Mode</span>
          <span class="ae-hcell ae-matte">TrkMat</span>
          <span class="ae-hcell ae-parent">Parent &amp; link</span>
        </div>
        <div class="ae-time ae-ruler">
          {Array.from({ length: 11 }, (_, i) => (
            <span key={i} class="ae-tick" style={{ left: `${i * 10}%` }}>
              {fmtNum((dur * i) / 10, 1)}s
            </span>
          ))}
          <span class="ae-ph" style={{ left: `${Math.min(100, (playhead.value / dur) * 100)}%` }} />
        </div>
      </div>
      <div class="ae-body">
        {shown.length === 0 && <div class="empty">No layers. Add one with + New layer.</div>}
        {shown.map(({ item, track }) => {
          const n = stack.findIndex((s) => s.item.id === item.id) + 1;
          const above = n > 1 ? stack[n - 2].item : null;
          return <LayerRow key={item.id} n={n} it={item} track={track} above={above} all={all} dur={dur} dragging={dragging} setDragging={setDragging} />;
        })}
      </div>
      {!c.layers && stack.length > 0 && <div class="ae-hint">Drag layers to reorder them in a layer comp (Make layer comp); here, use ↑ ↓ or Ctrl+] / Ctrl+[.</div>}
    </div>
  );
}
