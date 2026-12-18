import { submit } from "./blit.js";

// Supply the wasm-bindgen initializer and the page's two session controls.
// The initializer can also return a standalone tick function for a wgpu probe.
export async function startXR({
  init,
  enter,
  leave,
  canvas = document.querySelector("canvas"),
  report: r = {},
  status = () => {},
  onError = console.error,
  desktop = false,
  scale = 1,
  space = "local-floor",
  debug = false,
}) {
  const fail = (error) => {
    r.errors.push(String(error));
    onError(error);
  };
  if (!canvas || !enter || !leave)
    throw Error("Missing XR canvas or session controls");
  canvas.dataset.rawHandle = "1";
  const width = canvas.width,
    height = canvas.height;
  Object.assign(r, {
    browser: navigator.userAgent,
    backend: "WebGL2",
    webgpu: !!navigator.gpu,
    frames: 0,
    views: 0,
    running: false,
    errors: [],
    interruptions: 0,
    gpuMs: null,
    spaces: [],
    modes: {},
  });
  window.report = r;
  enter.disabled = leave.disabled = true;
  const gl = canvas.getContext("webgl2", {
    antialias: false,
    depth: false,
    stencil: false,
    alpha: false,
  });
  if (!gl) throw Error("WebGL2 unavailable");
  // wasm-bindgen returns the exports object. A standalone renderer can
  // instead supply its own frame callback without creating a Bevy App.
  const initialized = await init();
  const tick = typeof initialized === "function" ? initialized : window.xrTick;
  if (typeof tick !== "function") throw Error("Missing XR frame callback");
  let session, desktopId;
  function renderDesktop() {
    if (session) return;
    tick(null, null, null, performance.now());
    desktopId = requestAnimationFrame(renderDesktop);
  }
  renderDesktop();
  for (const mode of ["immersive-vr", "inline", "immersive-ar"])
    r.modes[mode] = !!(await navigator.xr
      ?.isSessionSupported(mode)
      .catch(() => false));
  const available =
    !["Disabled", "Mock", "OpenXR"].includes(r.requested) &&
    r.modes["immersive-vr"] &&
    !desktop;
  function idle() {
    enter.disabled = !available;
    leave.disabled = true;
    status(
      available
        ? "Ready · WebXR"
        : "Desktop · VR unavailable or disabled",
    );
  }
  idle();
  leave.onclick = () => session?.end().catch(fail);
  enter.onclick = async () => {
    enter.disabled = true;
    let s;
    try {
      s = await navigator.xr.requestSession("immersive-vr", {
        optionalFeatures: ["local-floor", "hand-tracking"],
      });
      session = s;
      cancelAnimationFrame(desktopId);
      s.addEventListener(
        "end",
        () => {
          if (session !== s) return;
          session = null;
          r.running = false;
          r.lastViews = r.views;
          r.views = 0;
          canvas.width = width;
          canvas.height = height;
          idle();
          renderDesktop();
        },
        { once: true },
      );
      s.addEventListener("visibilitychange", () => {
        r.visibility = s.visibilityState;
        if (r.visibility !== "visible") r.interruptions++;
      });
      await gl.makeXRCompatible();
      if (session !== s) return;
      const factor = Math.min(1.5, Math.max(0.25, Number(scale) || 1));
      const layer = new XRWebGLLayer(s, gl, {
        antialias: false,
        depth: false,
        stencil: false,
        framebufferScaleFactor: factor,
      });
      s.updateRenderState({
        baseLayer: layer,
        depthNear: 0.05,
        depthFar: 1000,
      });
      r.spaces = [];
      const spaces = Object.create(null);
      for (const name of ["local", "local-floor", "viewer"]) {
        try {
          spaces[name] = await s.requestReferenceSpace(name);
          r.spaces.push(name);
        } catch {}
      }
      if (session !== s) return;
      r.space = [space, "local-floor", "local", "viewer"].find(
        (n) => spaces[n],
      );
      if (!r.space) throw Error("No reference space");
      canvas.width = layer.framebufferWidth;
      canvas.height = layer.framebufferHeight;
      r.size = [canvas.width, canvas.height];
      r.running = true;
      r.frames = 0;
      leave.disabled = false;
      status("Immersive · " + r.space);
      let start,
        previous,
        total = 0,
        submitted = false;
      r.nominalHz = s.frameRate || null;
      r.estimatedMissed = r.nominalHz ? 0 : null;
      r.trackingLossFrames = 0;
      // Sample asynchronously. Never stall submission to wait for a GPU result.
      const timer = gl.getExtension("EXT_disjoint_timer_query_webgl2");
      const query = timer && gl.createQuery();
      r.gpuMs = null;
      let pending = false;
      if (query)
        s.addEventListener("end", () => gl.deleteQuery(query), { once: true });
      const describe = () =>
        (r.sources = Array.from(s.inputSources, (i) => ({
          hand: i.handedness,
          profiles: Array.from(i.profiles),
          mapping: i.gamepad?.mapping,
          buttons: i.gamepad?.buttons.length,
          axes: i.gamepad?.axes.length,
          skeleton: !!i.hand,
        })));
      describe();
      s.addEventListener("inputsourceschange", describe);

      function frame(time, f) {
        if (session !== s) return;
        try {
          const before = performance.now();
          if (
            pending &&
            gl.getQueryParameter(query, gl.QUERY_RESULT_AVAILABLE)
          ) {
            r.gpuMs = gl.getParameter(timer.GPU_DISJOINT_EXT)
              ? null
              : gl.getQueryParameter(query, gl.QUERY_RESULT) / 1e6;
            pending = false;
          }
          const sample =
            query &&
            !pending &&
            r.frames % 30 === 0 &&
            !gl.getQuery(timer.TIME_ELAPSED_EXT, gl.CURRENT_QUERY);
          if (sample) gl.beginQuery(timer.TIME_ELAPSED_EXT, query);
          try {
            tick(f, spaces[r.space], layer, time);
            if (r.views) {
              submit(gl, layer.framebuffer, !submitted);
              submitted = true;
            } else r.trackingLossFrames++;
          } finally {
            if (sample) {
              gl.endQuery(timer.TIME_ELAPSED_EXT);
              pending = true;
            }
          }
          if (previous && r.nominalHz)
            r.estimatedMissed += Math.max(
              0,
              Math.round(((time - previous) * r.nominalHz) / 1000) - 1,
            );
          previous = time;
          r.externalFramebuffer = !!layer.framebuffer;
          if (!r.frames || debug) {
            const err = gl.getError();
            if (err) throw Error("GL error " + err);
          }
          start ??= time;
          r.frames++;
          total += performance.now() - before;
          r.cpuMs = total / r.frames;
          r.fps = (1000 * (r.frames - 1)) / (time - start || 1);
          s.requestAnimationFrame(frame);
        } catch (e) {
          fail(e);
          s.end().catch(fail);
        }
      }
      s.requestAnimationFrame(frame);
    } catch (e) {
      if (s && session === s) await s.end().catch(fail);
      if (!session) idle();
      fail(e);
    }
  };
}
