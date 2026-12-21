// Called synchronously after Queue::present inside the XR callback.
export function submit(gl, target, check) {
  if (!target) return; // IWER uses the drawing buffer directly.
  const read = gl.getParameter(gl.READ_FRAMEBUFFER_BINDING);
  const draw = gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING);
  const scissor = gl.isEnabled(gl.SCISSOR_TEST);
  try {
    gl.disable(gl.SCISSOR_TEST);
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, target);
    if (
      check &&
      [gl.READ_FRAMEBUFFER, gl.DRAW_FRAMEBUFFER].some(
        (f) => gl.checkFramebufferStatus(f) !== gl.FRAMEBUFFER_COMPLETE,
      )
    )
      throw Error("Incomplete XR framebuffer");
    const w = gl.drawingBufferWidth,
      h = gl.drawingBufferHeight;
    gl.blitFramebuffer(0, 0, w, h, 0, 0, w, h, gl.COLOR_BUFFER_BIT, gl.NEAREST);
  } finally {
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, read);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, draw);
    if (scissor) gl.enable(gl.SCISSOR_TEST);
  }
}
