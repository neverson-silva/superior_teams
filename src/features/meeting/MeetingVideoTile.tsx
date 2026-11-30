import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";

const VERTEX_SHADER = `#version 300 es
out vec2 uv;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  uv = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

const BGRA_FRAGMENT_SHADER = `#version 300 es
precision mediump float;
uniform sampler2D frameTexture;
in vec2 uv;
out vec4 color;
void main() {
  color = texture(frameTexture, vec2(uv.x, 1.0 - uv.y)).bgra;
}`;

const I420_FRAGMENT_SHADER = `#version 300 es
precision mediump float;
uniform sampler2D yTexture;
uniform sampler2D uTexture;
uniform sampler2D vTexture;
in vec2 uv;
out vec4 color;
void main() {
  vec2 sampleUv = vec2(uv.x, 1.0 - uv.y);
  float y = (texture(yTexture, sampleUv).r - 0.0627451) * 1.1643836;
  float u = texture(uTexture, sampleUv).r - 0.5;
  float v = texture(vTexture, sampleUv).r - 0.5;
  color = vec4(y + 1.596027 * v, y - 0.391762 * u - 0.812968 * v, y + 2.017232 * u, 1.0);
}`;

export function MeetingVideoTile({ frameKey, label }: { frameKey: string; label: string }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const fallbackCanvasRef = useRef<HTMLCanvasElement>(null);
  const [usingFallback, setUsingFallback] = useState(false);

  useEffect(() => {
    const canvas = canvasRef.current;
    const fallbackCanvas = fallbackCanvasRef.current;
    const context2d = fallbackCanvas?.getContext("2d", { alpha: false, desynchronized: true });
    const gl = canvas?.getContext("webgl2", { alpha: false, antialias: false, desynchronized: true, powerPreference: "high-performance" });
    if (!canvas || !fallbackCanvas || !context2d) return;

    const bgraProgram = gl ? createProgram(gl, BGRA_FRAGMENT_SHADER) : null;
    const i420Program = gl ? createProgram(gl, I420_FRAGMENT_SHADER) : null;
    const bgraTexture = gl?.createTexture() ?? null;
    const yTexture = gl?.createTexture() ?? null;
    const uTexture = gl?.createTexture() ?? null;
    const vTexture = gl?.createTexture() ?? null;
    let gpuAvailable = Boolean(gl && bgraProgram && i420Program && bgraTexture && yTexture && uTexture && vTexture);
    setUsingFallback(!gpuAvailable);

    if (gl && gpuAvailable && bgraProgram && i420Program && bgraTexture && yTexture && uTexture && vTexture) {
      configureTexture(gl, bgraTexture);
      configureTexture(gl, yTexture);
      configureTexture(gl, uTexture);
      configureTexture(gl, vTexture);
      gl.useProgram(bgraProgram);
      gl.uniform1i(gl.getUniformLocation(bgraProgram, "frameTexture"), 0);
      gl.useProgram(i420Program);
      gl.uniform1i(gl.getUniformLocation(i420Program, "yTexture"), 0);
      gl.uniform1i(gl.getUniformLocation(i420Program, "uTexture"), 1);
      gl.uniform1i(gl.getUniformLocation(i420Program, "vTexture"), 2);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    }

    const onContextLost = (event: Event) => {
      event.preventDefault();
      gpuAvailable = false;
      setUsingFallback(true);
    };
    canvas.addEventListener("webglcontextlost", onContextLost, false);

    let stopped = false;
    let timer = 0;
    let unlisten: (() => void) | undefined;
    let reading = false;
    let readPending = false;
    let fallbackPolling = false;
    let width = 0;
    let height = 0;
    let bgraTextureWidth = 0;
    let bgraTextureHeight = 0;
    let i420TextureWidth = 0;
    let i420TextureHeight = 0;
    let revision = 0;
    let hasFrame = false;
    let fallbackImage: ImageData | null = null;
    if (gl && gpuAvailable) {
      gl.clearColor(0.08, 0.08, 0.09, 1);
      gl.clear(gl.COLOR_BUFFER_BIT);
    }
    context2d.fillStyle = "#171717";
    context2d.fillRect(0, 0, fallbackCanvas.width, fallbackCanvas.height);

    const setCanvasSize = (nextWidth: number, nextHeight: number) => {
      if (width === nextWidth && height === nextHeight) return false;
      width = nextWidth;
      height = nextHeight;
      canvas.width = width;
      canvas.height = height;
      fallbackCanvas.width = width;
      fallbackCanvas.height = height;
      fallbackImage = context2d.createImageData(width, height);
      if (gl && gpuAvailable) gl.viewport(0, 0, width, height);
      return true;
    };

    const readFrame = async () => {
      if (stopped || document.hidden) return;
      if (reading) {
        readPending = true;
        return;
      }
      reading = true;
      do {
        readPending = false;
        try {
          const response = await fetch(`meeting-media://localhost/?key=${encodeURIComponent(frameKey)}&since=${revision}`, { cache: "no-store" });
          const nextRevision = Number(response.headers.get("X-Frame-Revision"));
          if (Number.isSafeInteger(nextRevision) && nextRevision >= 0) revision = nextRevision;
          if (response.status === 404) {
            if (hasFrame) {
              if (gl && gpuAvailable) gl.clear(gl.COLOR_BUFFER_BIT);
              context2d.clearRect(0, 0, fallbackCanvas.width, fallbackCanvas.height);
              hasFrame = false;
            }
          } else if (response.ok && response.status !== 204) {
            const nextWidth = Number(response.headers.get("X-Frame-Width"));
            const nextHeight = Number(response.headers.get("X-Frame-Height"));
            if (nextWidth > 0 && nextHeight > 0) {
              setCanvasSize(nextWidth, nextHeight);
              const pixels = new Uint8Array(await response.arrayBuffer());
              const format = response.headers.get("X-Frame-Format");
              if (format === "i420") {
                const nextChromaWidth = Number(response.headers.get("X-Frame-Chroma-Width")) || Math.ceil(nextWidth / 2);
                const nextChromaHeight = Number(response.headers.get("X-Frame-Chroma-Height")) || Math.ceil(nextHeight / 2);
                const yLength = nextWidth * nextHeight;
                const chromaLength = nextChromaWidth * nextChromaHeight;
                if (pixels.byteLength === yLength + chromaLength * 2) {
                  if (gl && gpuAvailable && i420Program && yTexture && uTexture && vTexture && !gl.isContextLost()) {
                    const texturesResized = i420TextureWidth !== nextWidth || i420TextureHeight !== nextHeight;
                    uploadPlane(gl, yTexture, nextWidth, nextHeight, pixels.subarray(0, yLength), texturesResized);
                    uploadPlane(gl, uTexture, nextChromaWidth, nextChromaHeight, pixels.subarray(yLength, yLength + chromaLength), texturesResized);
                    uploadPlane(gl, vTexture, nextChromaWidth, nextChromaHeight, pixels.subarray(yLength + chromaLength), texturesResized);
                    i420TextureWidth = nextWidth;
                    i420TextureHeight = nextHeight;
                    gl.useProgram(i420Program);
                    bindTexture(gl, 0, yTexture);
                    bindTexture(gl, 1, uTexture);
                    bindTexture(gl, 2, vTexture);
                    gl.drawArrays(gl.TRIANGLES, 0, 3);
                  } else {
                    gpuAvailable = false;
                    setUsingFallback(true);
                    if (fallbackImage && fallbackImage.width === nextWidth && fallbackImage.height === nextHeight) {
                      convertI420ToRgba(pixels, nextWidth, nextHeight, nextChromaWidth, nextChromaHeight, fallbackImage.data);
                      context2d.putImageData(fallbackImage, 0, 0);
                    }
                  }
                }
              } else if (pixels.byteLength === nextWidth * nextHeight * 4) {
                if (gl && gpuAvailable && bgraProgram && bgraTexture && !gl.isContextLost()) {
                  gl.useProgram(bgraProgram);
                  bindTexture(gl, 0, bgraTexture);
                  if (bgraTextureWidth !== nextWidth || bgraTextureHeight !== nextHeight) {
                    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
                    bgraTextureWidth = nextWidth;
                    bgraTextureHeight = nextHeight;
                  } else {
                    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
                  }
                  gl.drawArrays(gl.TRIANGLES, 0, 3);
                } else {
                  gpuAvailable = false;
                  setUsingFallback(true);
                  if (fallbackImage && fallbackImage.width === nextWidth && fallbackImage.height === nextHeight) {
                    const rgba = fallbackImage.data;
                    for (let offset = 0; offset < pixels.length; offset += 4) {
                      rgba[offset] = pixels[offset + 2];
                      rgba[offset + 1] = pixels[offset + 1];
                      rgba[offset + 2] = pixels[offset];
                      rgba[offset + 3] = pixels[offset + 3];
                    }
                    context2d.putImageData(fallbackImage, 0, 0);
                  }
                }
              }
              hasFrame = true;
            }
          }
        } catch {
          // Camera frames are opportunistic; a missed fetch never interrupts the call.
        }
      } while (!stopped && readPending);
      reading = false;
    };

    const poll = async () => {
      if (stopped) return;
      if (document.hidden) {
        timer = window.setTimeout(poll, 300);
        return;
      }
      await readFrame();
      if (!stopped) timer = window.setTimeout(poll, 33);
    };

    const onVisibilityChange = () => {
      if (!document.hidden) void readFrame();
    };
    const startFallbackPolling = () => {
      if (stopped || fallbackPolling) return;
      fallbackPolling = true;
      void poll();
    };
    const subscribe = async () => {
      try {
        const dispose = frameKey === "local-preview"
          ? await listen<{ type: string }>("meeting-preview-update", ({ payload }) => {
            if (payload.type === "frame") void readFrame();
          })
          : await listen<{ type: string; key?: string }>("meeting-video-update", ({ payload }) => {
            if (payload.key === frameKey && (payload.type === "frame" || payload.type === "stopped")) {
              void readFrame();
            }
          });
        if (stopped) {
          dispose();
          return;
        }
        unlisten = dispose;
        document.addEventListener("visibilitychange", onVisibilityChange);
        void readFrame();
      } catch {
        startFallbackPolling();
      }
    };
    void subscribe();

    return () => {
      stopped = true;
      window.clearTimeout(timer);
      unlisten?.();
      document.removeEventListener("visibilitychange", onVisibilityChange);
      canvas.removeEventListener("webglcontextlost", onContextLost);
      if (gl) {
        if (bgraTexture) gl.deleteTexture(bgraTexture);
        if (yTexture) gl.deleteTexture(yTexture);
        if (uTexture) gl.deleteTexture(uTexture);
        if (vTexture) gl.deleteTexture(vTexture);
        if (bgraProgram) gl.deleteProgram(bgraProgram);
        if (i420Program) gl.deleteProgram(i420Program);
      }
    };
  }, [frameKey]);

  return <div className="absolute inset-0">
    <canvas ref={canvasRef} aria-label={label} className={`absolute inset-0 h-full w-full object-contain ${usingFallback ? "hidden" : "block"}`} />
    <canvas ref={fallbackCanvasRef} aria-label={label} className={`absolute inset-0 h-full w-full object-contain ${usingFallback ? "block" : "hidden"}`} />
  </div>;
}

function configureTexture(gl: WebGL2RenderingContext, texture: WebGLTexture) {
  gl.bindTexture(gl.TEXTURE_2D, texture);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
}

function bindTexture(gl: WebGL2RenderingContext, index: number, texture: WebGLTexture) {
  gl.activeTexture(gl.TEXTURE0 + index);
  gl.bindTexture(gl.TEXTURE_2D, texture);
}

function uploadPlane(gl: WebGL2RenderingContext, texture: WebGLTexture, width: number, height: number, plane: Uint8Array, resized: boolean) {
  bindTexture(gl, 0, texture);
  if (resized) {
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, width, height, 0, gl.RED, gl.UNSIGNED_BYTE, plane);
  } else {
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RED, gl.UNSIGNED_BYTE, plane);
  }
}

function convertI420ToRgba(pixels: Uint8Array, width: number, height: number, chromaWidth: number, chromaHeight: number, rgba: Uint8ClampedArray) {
  const yLength = width * height;
  const chromaLength = chromaWidth * chromaHeight;
  const uOffset = yLength;
  const vOffset = yLength + chromaLength;
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const luma = Math.max(0, pixels[y * width + x] - 16);
      const chromaIndex = Math.min(chromaHeight - 1, y >> 1) * chromaWidth + Math.min(chromaWidth - 1, x >> 1);
      const u = pixels[uOffset + chromaIndex] - 128;
      const v = pixels[vOffset + chromaIndex] - 128;
      const target = (y * width + x) * 4;
      rgba[target] = clampByte((298 * luma + 409 * v + 128) >> 8);
      rgba[target + 1] = clampByte((298 * luma - 100 * u - 208 * v + 128) >> 8);
      rgba[target + 2] = clampByte((298 * luma + 516 * u + 128) >> 8);
      rgba[target + 3] = 255;
    }
  }
}

function clampByte(value: number) {
  return Math.max(0, Math.min(255, value));
}

function createProgram(gl: WebGL2RenderingContext, fragmentSource: string) {
  const vertex = compileShader(gl, gl.VERTEX_SHADER, VERTEX_SHADER);
  const fragment = compileShader(gl, gl.FRAGMENT_SHADER, fragmentSource);
  if (!vertex || !fragment) return null;
  const program = gl.createProgram();
  if (!program) return null;
  gl.attachShader(program, vertex);
  gl.attachShader(program, fragment);
  gl.linkProgram(program);
  gl.deleteShader(vertex);
  gl.deleteShader(fragment);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    gl.deleteProgram(program);
    return null;
  }
  return program;
}

function compileShader(gl: WebGL2RenderingContext, type: number, source: string) {
  const shader = gl.createShader(type);
  if (!shader) return null;
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    gl.deleteShader(shader);
    return null;
  }
  return shader;
}
