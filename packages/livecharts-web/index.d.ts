// Type definitions for livecharts-web (src/index.js). Sizes and coordinates are CSS pixels.

/** A spec (spec/SPEC.md): a chart, or a layout with "charts". Its JSON text is accepted too. */
export type Spec = Record<string, unknown>;

/** An update operation (SPEC.md 5a), e.g. { op: 'append', target: 'sales', values: [5] }. */
export type Operation = { op: string; [key: string]: unknown };

/** What Document.apply returns: the last operation's result, or why the operations were rejected. */
export type ApplyResult = { ok: true; result: unknown } | { ok: false; error: string };

/** An event a chart raised (SPEC.md 5b). */
export interface ChartEvent {
  /** "dataPointerDown", "hoveredPointsChanged", "updateStarted", "propertyChanged", "pointerDown", ... */
  event: string;
  /** The chart's spec id. */
  chart: string;
  [key: string]: unknown;
}

export type PointerKind = 'move' | 'down' | 'up' | 'leave' | 'wheel' | 'pinch';

/** The engine's text host: how text is measured (browserText() measures with the page's fonts). */
export interface TextHost {
  /** The family of SKTypeface.Default. */
  defaultFamily(): string;
  /** Whether the family can be drawn. */
  hasFamily(family: string): boolean;
  /** [ascent, descent, leading, capHeight, xHeight] at 2048 px, positive. slant: 0 upright, 1 italic, 2 oblique. */
  metrics(family: string, weight: number, slant: number): ArrayLike<number>;
  /** One advance per code point at 512 px, the pair kerning added to the pair's first. */
  shape(family: string, weight: number, slant: number, text: string): ArrayLike<number>;
}

export interface EngineOptions {
  /** The engine's wasm: a URL, a Response, bytes or a compiled module. Default: the package's dist/livecharts.wasm. */
  wasm?: string | URL | Response | Promise<Response> | BufferSource | WebAssembly.Module;
  /** Default: browserText(). */
  text?: TextHost;
  /**
   * Where the world map comes from when a map chart first needs it: a URL, or a function that returns its GeoJSON
   * text. Default: the package's dist/world.geojson. null: never fetched.
   */
  worldMap?: string | URL | (() => string | Promise<string>) | null;
  /**
   * "animationFrame" (default): the update throttle (50 ms), the draw loop of the mounted charts and the zoom's
   * fit (300 ms) run by themselves. "manual": the host measures, takes frames and fits.
   */
  scheduler?: 'animationFrame' | 'manual';
  /** Real time (ms) and the local time (ms since 1970, the expressions' now()); for tests. */
  clock?: { now?(): number; localNow?(): number };
}

export interface LoadOptions {
  /** Default true. */
  animations?: boolean;
  /** GeoJSON maps to register first: { name: text }. */
  maps?: Record<string, string>;
}

/** An engine call that failed. */
export class LiveChartsError extends Error {
  /** The engine trapped (a panic): this instance takes no more calls until Engine.restart. */
  readonly dead: boolean;
}

/** Starts an engine (compiles and instantiates the wasm). */
export function createEngine(options?: EngineOptions): Promise<Engine>;

export class Engine {
  readonly scheduler: 'animationFrame' | 'manual';
  /** The message of the panic that stopped the engine, or null while it runs. */
  readonly dead: string | null;
  /** Loads a spec; fetches the world map first (once) when a map chart needs it. */
  load(spec: Spec | string, options?: LoadOptions): Promise<Document>;
  /** load, without fetching: throws when a map the spec needs is not registered. */
  loadSync(spec: Spec | string, options?: LoadOptions): Document;
  /** Registers a GeoJSON map under the name a spec's activeMap "source" uses ("world": the default map). */
  registerMap(name: string, geojson: string): void;
  /** Fetches and registers the world map (once). */
  loadWorldMap(): Promise<void>;
  /** Freezes LiveCharts' animation clock at ms for every chart; null (or a negative value): real time. */
  setClock(ms: number | null): void;
  /** "error": the engine stopped after a panic. Returns a function that unsubscribes. */
  on(event: 'error', handler: (error: LiveChartsError) => void): () => void;
  /** A new wasm instance after a panic: maps registered again, the clock kept, the old documents gone. */
  restart(): Promise<Engine>;
}

export class Document {
  readonly engine: Engine;
  readonly id: number;
  /** The spec as loaded (null when it was text that is not JSON). */
  readonly spec: Spec | null;
  /** One chart, or one per entry of a layout's "charts". */
  readonly charts: Chart[];
  /** A chart by its spec id or index. */
  chart(key: string | number): Chart | undefined;
  /** Update operations: never throws for a rejected operation or a stopped engine. */
  apply(ops: Operation | Operation[] | string): ApplyResult;
  /**
   * Subscribes to an event by name, or "*" for all; the handler runs after the engine call that raised the event
   * returned. Returns a function that unsubscribes.
   */
  on(event: string, handler: (event: ChartEvent) => void): () => void;
  /** Takes the events waiting in the engine (those of a document without subscribers), oldest first. */
  events(): ChartEvent[];
  /** Removes the document; its views stop. */
  remove(): void;
}

export class Chart {
  readonly document: Document;
  readonly index: number;
  /** The engine's handle. */
  readonly handle: number;
  /** The chart's spec id ("id", or "chart{index}"); events carry it as "chart". */
  readonly id: string;
  /** The chart's entry in the spec. */
  readonly spec: Spec | undefined;
  /** The view it is mounted on, if any. */
  readonly view: View | null;
  resize(width: number, height: number): void;
  /** value: the button of a down or an up (0 primary, 2 secondary), a wheel's deltaY, a pinch's scale. */
  pointer(kind: PointerKind, x?: number, y?: number, value?: number): void;
  /** Measures now, at the current clock. */
  measure(): void;
  readonly pending: boolean;
  readonly zoomFitPending: boolean;
  zoomFit(): void;
  /** The next frame (buffer v2, spec/BUFFER.md) when the chart changed, else null. Not for a mounted chart. */
  frame(): Float32Array | null;
  /** LiveCharts' Unload (a view's unmount does it). */
  detach(): void;
  /** LiveCharts' Load (a view's mount does it). */
  attach(): void;
  readonly stats: { ms: number; count: number; measures: number };
}

export interface MountOptions {
  /** Forward the canvas' pointer input (default true). */
  interactive?: boolean;
  /** Device pixels per CSS pixel; default devicePixelRatio, followed when it changes. */
  dpr?: number;
  /** A fixed size; by default the canvas' layout size, followed with a ResizeObserver. */
  size?: [number, number];
  /** The painter's warnings (default console.warn). */
  onWarn?: (message: string) => void;
}

/** Mounts a chart on a canvas: sized to it (HiDPI), painted on every new frame, fed its pointer input. */
export function mount(chart: Chart, canvas: HTMLCanvasElement, options?: MountOptions): View;

export class View {
  readonly chart: Chart;
  readonly canvas: HTMLCanvasElement;
  readonly dpr: number;
  resize(width: number, height: number): void;
  /** Stops painting and listening; the chart is detached until it is mounted again. */
  unmount(): void;
}

/** Loads a spec in a shared engine and mounts its charts on the canvases (one per chart). */
export function render(
  canvas: HTMLCanvasElement | HTMLCanvasElement[],
  spec: Spec | string,
  options?: LoadOptions & MountOptions & { engine?: Engine },
): Promise<Document>;

/** The page's fonts as the engine's text host. */
export function browserText(options?: { defaultFamily?: string }): TextHost & {
  cssFont(family: string, weight: number, slant: number, size: number): string;
};

/** The CSS font the engine measures with and the painter draws with. */
export function cssFont(family: string, weight: number, slant: number, size: number): string;

/** Paints a buffer v2 frame (CSS pixels) on a 2D context of dpr device pixels per CSS pixel. */
export function paint(ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D, frame: Float32Array, dpr?: number): void;

export class Painter {
  constructor(options?: { onWarn?: (message: string) => void });
  paint(ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D, frame: Float32Array, dpr?: number): void;
}
