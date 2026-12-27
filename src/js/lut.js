/* LUT preview (page mode only): a WebGL shader applies the
   selected .cube / built-in preset LUT to the visible page(s) on
   an overlay canvas. Originals are never modified or saved, and
   scroll (webtoon) mode, the magnifier, and compare view are
   intentionally untouched so scrolling pays nothing. The overlay
   copies the page img's box and trim clip/transform and carries
   the same CSS correction filter, so brightness/contrast/gamma
   apply after the LUT. One shared GL context renders each page;
   the image texture is cached per page URL (spread = 2 pages). */
// <imports>
import { t } from './i18n.js';
import { $, els, reader, settings, view, zoom } from './state.js';
import { loadImageEl } from './trim.js';
import { saveSettings, toast } from './util.js';
// </imports>

const presetCache = new Map(); // preset id -> parsed LUT
const fileCache = new Map(); // path -> parsed LUT (session only)
let currentKey = '';
let currentLut = null;
let failedKey = '';
let glState = null; // {canvas, gl, locs} once initialized
let glUnavailable = false;
let lutTexture = null;
let shaperTexture = null;
let lutTextureKey = '';
let lutGeneration = 0; // bumps on re-upload (same file reloaded)
const imageTextures = new Map(); // src -> {tex, w, h}
const imageTexturePending = new Map(); // src -> Promise<entry>
const overlays = new Map(); // img -> canvas.lut-overlay
let renderRaf = 0;
let renderToken = 0;
let lastRenderKey = '';
let pendingRenderKey = '';

function lutActive() {
  return view === 'reader' && reader && reader.mode === 'book'
    && settings.lutEnabled && settings.lutSelected
    && Number(settings.lutStrength) > 0;
}
function lutErrorToast(err) {
  const msg = String((err && err.message) || err || '');
  toast(t(msg.includes('LUT_TOO_LARGE') ? 'lut.tooLarge' : 'lut.loadFailed'));
}

/* ---------- WebGL ---------- */
const VERT = `
attribute vec2 aPos;
varying vec2 vUv;
void main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }`;
const FRAG = `
precision highp float;
varying vec2 vUv;
uniform sampler2D uImage;
uniform sampler2D uLut;
uniform sampler2D uShaper;
uniform float uLutSize;
uniform float uShaperSize;
uniform float uMode; /* 0 = 3D, 1 = 1D, 2 = 1D shaper + 3D */
uniform vec3 uDomainMin;
uniform vec3 uDomainMax;
uniform float uStrength;
vec3 sample1d(sampler2D tex, float size, vec3 c) {
  vec3 x = clamp(c, 0.0, 1.0) * (size - 1.0);
  return vec3(
    texture2D(tex, vec2((x.r + 0.5) / size, 0.5)).r,
    texture2D(tex, vec2((x.g + 0.5) / size, 0.5)).g,
    texture2D(tex, vec2((x.b + 0.5) / size, 0.5)).b);
}
vec3 sampleSlice(vec3 c, float blue) {
  float size = uLutSize;
  vec2 uv = vec2(
    (blue * size + clamp(c.r, 0.0, 1.0) * (size - 1.0) + 0.5) / (size * size),
    (clamp(c.g, 0.0, 1.0) * (size - 1.0) + 0.5) / size);
  return texture2D(uLut, uv).rgb;
}
vec3 sample3d(vec3 c) {
  float size = uLutSize;
  float b = clamp(c.b, 0.0, 1.0) * (size - 1.0);
  float b0 = min(floor(b), size - 2.0);
  return mix(sampleSlice(c, b0), sampleSlice(c, b0 + 1.0), b - b0);
}
void main() {
  vec4 src = texture2D(uImage, vUv);
  vec3 norm = clamp((src.rgb - uDomainMin) / (uDomainMax - uDomainMin), 0.0, 1.0);
  vec3 graded;
  if (uMode > 0.5 && uMode < 1.5) {
    graded = sample1d(uLut, uLutSize, norm);
  } else {
    vec3 shaped = uMode > 1.5 ? sample1d(uShaper, uShaperSize, norm) : norm;
    graded = sample3d(shaped);
  }
  vec3 mixed = clamp(mix(src.rgb, graded, uStrength), 0.0, 1.0);
  gl_FragColor = vec4(mixed * src.a, src.a);
}`;

function initGl() {
  if (glState) return glState;
  if (glUnavailable) return null;
  try {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl', {
      alpha: true, antialias: false, preserveDrawingBuffer: true,
    }) || canvas.getContext('experimental-webgl');
    if (!gl) throw new Error('no webgl');
    const compile = (type, source) => {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        throw new Error(gl.getShaderInfoLog(shader) || 'shader');
      }
      return shader;
    };
    const program = gl.createProgram();
    gl.attachShader(program, compile(gl.VERTEX_SHADER, VERT));
    gl.attachShader(program, compile(gl.FRAGMENT_SHADER, FRAG));
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      throw new Error(gl.getProgramInfoLog(program) || 'link');
    }
    gl.useProgram(program);
    const buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER,
      new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const aPos = gl.getAttribLocation(program, 'aPos');
    gl.enableVertexAttribArray(aPos);
    gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);
    const locs = {};
    for (const name of ['uImage', 'uLut', 'uShaper', 'uLutSize',
      'uShaperSize', 'uMode', 'uDomainMin', 'uDomainMax', 'uStrength']) {
      locs[name] = gl.getUniformLocation(program, name);
    }
    gl.uniform1i(locs.uImage, 0);
    gl.uniform1i(locs.uLut, 1);
    gl.uniform1i(locs.uShaper, 2);
    glState = { canvas, gl, locs };
    return glState;
  } catch {
    glUnavailable = true;
    toast(t('lut.unavailable'));
    return null;
  }
}

function makeTexture(gl, width, height, pixels) {
  const tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0,
    gl.RGBA, gl.UNSIGNED_BYTE, pixels);
  return tex;
}
const toByte = (v) => Math.round(Math.min(1, Math.max(0, v)) * 255);
/* 3D LUT -> 2D atlas (blue slices side by side); byte precision
   with linear filtering matches hald-clut practice. Values
   outside 0..1 clamp, which is right for a display preview. */
function lutAtlasPixels(lut) {
  const { size, data } = lut;
  if (lut.type === '1d') {
    const pixels = new Uint8Array(size * 4);
    for (let i = 0; i < size; i += 1) {
      pixels[i * 4] = toByte(data[i * 3]);
      pixels[i * 4 + 1] = toByte(data[i * 3 + 1]);
      pixels[i * 4 + 2] = toByte(data[i * 3 + 2]);
      pixels[i * 4 + 3] = 255;
    }
    return { width: size, height: 1, pixels };
  }
  const width = size * size;
  const pixels = new Uint8Array(width * size * 4);
  for (let b = 0; b < size; b += 1) {
    for (let g = 0; g < size; g += 1) {
      for (let r = 0; r < size; r += 1) {
        const src = (((b * size) + g) * size + r) * 3;
        const dst = ((g * width) + (b * size) + r) * 4;
        pixels[dst] = toByte(data[src]);
        pixels[dst + 1] = toByte(data[src + 1]);
        pixels[dst + 2] = toByte(data[src + 2]);
        pixels[dst + 3] = 255;
      }
    }
  }
  return { width, height: size, pixels };
}
function uploadLutTexture(key, lut) {
  const state = initGl();
  if (!state || lutTextureKey === key) return !!state;
  const { gl } = state;
  if (lutTexture) gl.deleteTexture(lutTexture);
  if (shaperTexture) gl.deleteTexture(shaperTexture);
  shaperTexture = null;
  gl.activeTexture(gl.TEXTURE1);
  const atlas = lutAtlasPixels(lut);
  lutTexture = makeTexture(gl, atlas.width, atlas.height, atlas.pixels);
  if (lut.shaper) {
    gl.activeTexture(gl.TEXTURE2);
    const shaper = lutAtlasPixels({ type: '1d', ...lut.shaper });
    shaperTexture = makeTexture(gl, shaper.width, shaper.height, shaper.pixels);
  }
  lutTextureKey = key;
  lutGeneration += 1;
  return true;
}

/* Decoded source for the GL texture. Asset-protocol URLs need a
   CORS-clean load or texImage2D throws; mirror trim.js's ladder. */
async function loadSource(src) {
  try {
    return await loadImageEl(src, true);
  } catch {
    try {
      const res = await fetch(src);
      if (!res.ok) throw new Error('fetch failed');
      return await createImageBitmap(await res.blob());
    } catch {
      return loadImageEl(src, false);
    }
  }
}
async function uploadImageTexture(src) {
  const state = initGl();
  if (!state) return null;
  let source = await loadSource(src);
  const { gl } = state;
  let w = source.naturalWidth || source.width;
  let h = source.naturalHeight || source.height;
  // Cap the texture: an original-size panorama can exceed
  // MAX_TEXTURE_SIZE (incomplete texture = black page) and the
  // overlay backing store is capped well below this anyway.
  const maxDim = Math.min(4096, gl.getParameter(gl.MAX_TEXTURE_SIZE) || 4096);
  if (Math.max(w, h) > maxDim) {
    const scale = maxDim / Math.max(w, h);
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(w * scale));
    canvas.height = Math.max(1, Math.round(h * scale));
    canvas.getContext('2d').drawImage(source, 0, 0, canvas.width, canvas.height);
    if (source.close) source.close();
    source = canvas;
    w = canvas.width;
    h = canvas.height;
  }
  const tex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
  gl.getError(); // drain stale errors so the check below is ours
  try {
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
  } finally {
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    if (source.close) source.close();
  }
  if (gl.getError() !== gl.NO_ERROR) {
    // Tainted source (no CORS) or GPU refusal: original stays visible.
    gl.deleteTexture(tex);
    return null;
  }
  const entry = { tex, w, h };
  imageTextures.set(src, entry);
  while (imageTextures.size > 2) {
    const oldest = imageTextures.keys().next().value;
    gl.deleteTexture(imageTextures.get(oldest).tex);
    imageTextures.delete(oldest);
  }
  return entry;
}
function imageTexture(src) {
  const cached = imageTextures.get(src);
  if (cached) {
    imageTextures.delete(src);
    imageTextures.set(src, cached); // LRU touch
    return Promise.resolve(cached);
  }
  if (!imageTexturePending.has(src)) {
    imageTexturePending.set(src, uploadImageTexture(src)
      .catch(() => null)
      .finally(() => imageTexturePending.delete(src)));
  }
  return imageTexturePending.get(src);
}

/* ---------- LUT selection / loading ---------- */
async function ensureCurrentLut() {
  const key = settings.lutSelected;
  if (!key) { currentKey = ''; currentLut = null; return false; }
  if (key === currentKey && currentLut) return true;
  if (key === failedKey) return false;
  try {
    let lut;
    if (key.startsWith('preset:')) {
      const id = key.slice(7);
      if (!presetCache.has(id)) presetCache.set(id, ComicCore.lutPresetData(id));
      lut = presetCache.get(id);
    } else {
      const path = key.slice(5);
      if (!fileCache.has(path)) {
        const text = await window.viewer.readLutFile(path);
        fileCache.set(path, ComicCore.parseCubeLut(text));
        while (fileCache.size > 4) {
          fileCache.delete(fileCache.keys().next().value);
        }
      }
      lut = fileCache.get(path);
    }
    if (settings.lutSelected !== key) return false; // superseded
    if (!uploadLutTexture(key, lut)) return false;
    currentKey = key;
    currentLut = lut;
    failedKey = '';
    return true;
  } catch (err) {
    if (settings.lutSelected === key) {
      failedKey = key;
      currentKey = '';
      currentLut = null;
      lutErrorToast(err);
    }
    return false;
  }
}

/* ---------- overlay rendering ---------- */
function clearOverlays() {
  for (const canvas of overlays.values()) canvas.remove();
  overlays.clear();
  lastRenderKey = '';
}
function visiblePageImgs() {
  return [...els.bookStage.querySelectorAll('img')]
    .filter((img) => img.complete && img.naturalWidth && img.src
      && !/\.gif($|\?)/i.test(img.alt || img.src));
}
function renderKeyFor(imgs) {
  return [
    currentKey, lutGeneration, settings.lutStrength, zoom.toFixed(2),
    ...imgs.map((img) => [
      img.src, img.offsetLeft, img.offsetTop,
      img.offsetWidth, img.offsetHeight,
      img.style.clipPath, img.style.transform,
    ].join(':')),
  ].join('|');
}
async function renderOverlay(img, canvas, token) {
  const boxW = img.offsetWidth;
  const boxH = img.offsetHeight;
  if (!boxW || !boxH) return;
  // Content rect inside the img box (object-fit: contain letterbox
  // in fit-screen; other fits size the box to the image).
  let cx = 0; let cy = 0; let cw = boxW; let ch = boxH;
  if (getComputedStyle(img).objectFit === 'contain') {
    const scale = Math.min(boxW / img.naturalWidth, boxH / img.naturalHeight);
    cw = img.naturalWidth * scale;
    ch = img.naturalHeight * scale;
    cx = (boxW - cw) / 2;
    cy = (boxH - ch) / 2;
  }
  let scale = Math.min(window.devicePixelRatio || 1, 2)
    * Math.min(Math.max(zoom, 1), 2.5);
  const maxPixels = 9 * 1024 * 1024;
  if (boxW * boxH * scale * scale > maxPixels) {
    scale = Math.sqrt(maxPixels / (boxW * boxH));
  }
  const backingW = Math.max(1, Math.round(boxW * scale));
  const backingH = Math.max(1, Math.round(boxH * scale));
  if (canvas.width !== backingW) canvas.width = backingW;
  if (canvas.height !== backingH) canvas.height = backingH;
  canvas.style.left = `${img.offsetLeft}px`;
  canvas.style.top = `${img.offsetTop}px`;
  canvas.style.width = `${boxW}px`;
  canvas.style.height = `${boxH}px`;
  canvas.style.clipPath = img.style.clipPath || '';
  canvas.style.transform = img.style.transform || '';
  canvas.style.transformOrigin = img.style.transformOrigin || '';

  const entry = await imageTexture(img.src).catch(() => null);
  if (!entry || token !== renderToken || !img.isConnected) return;
  const state = initGl();
  if (!state || !currentLut) return;
  const { canvas: glCanvas, gl, locs } = state;
  const sx = backingW / boxW;
  const sy = backingH / boxH;
  glCanvas.width = Math.max(1, Math.round(cw * sx));
  glCanvas.height = Math.max(1, Math.round(ch * sy));
  gl.viewport(0, 0, glCanvas.width, glCanvas.height);
  gl.clearColor(0, 0, 0, 0);
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, entry.tex);
  gl.activeTexture(gl.TEXTURE1);
  gl.bindTexture(gl.TEXTURE_2D, lutTexture);
  gl.activeTexture(gl.TEXTURE2);
  gl.bindTexture(gl.TEXTURE_2D, shaperTexture);
  gl.uniform1f(locs.uLutSize, currentLut.size);
  gl.uniform1f(locs.uShaperSize, currentLut.shaper ? currentLut.shaper.size : 2);
  gl.uniform1f(locs.uMode,
    currentLut.type === '1d' ? 1 : (currentLut.shaper ? 2 : 0));
  gl.uniform3fv(locs.uDomainMin, currentLut.domainMin);
  gl.uniform3fv(locs.uDomainMax, currentLut.domainMax);
  gl.uniform1f(locs.uStrength,
    Math.min(100, Math.max(0, Number(settings.lutStrength) || 0)) / 100);
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  const ctx = canvas.getContext('2d');
  ctx.clearRect(0, 0, backingW, backingH);
  ctx.drawImage(glCanvas, cx * sx, cy * sy, cw * sx, ch * sy);
}
async function renderOverlays() {
  const token = ++renderToken;
  if (!lutActive()) { clearOverlays(); return; }
  if (!(await ensureCurrentLut()) || token !== renderToken || !lutActive()) {
    if (token === renderToken) clearOverlays();
    return;
  }
  const imgs = visiblePageImgs();
  const key = renderKeyFor(imgs);
  if (key === lastRenderKey || key === pendingRenderKey) return;
  pendingRenderKey = key;
  for (const [img, canvas] of [...overlays]) {
    if (!imgs.includes(img)) {
      canvas.remove();
      overlays.delete(img);
    }
  }
  for (const img of imgs) {
    if (!overlays.has(img)) {
      const canvas = document.createElement('canvas');
      canvas.className = 'lut-overlay';
      canvas.setAttribute('aria-hidden', 'true');
      overlays.set(img, canvas);
      els.bookStage.appendChild(canvas);
    }
  }
  for (const img of imgs) {
    await renderOverlay(img, overlays.get(img), token);
    if (token !== renderToken) {
      if (pendingRenderKey === key) pendingRenderKey = '';
      return;
    }
  }
  if (pendingRenderKey === key) pendingRenderKey = '';
  lastRenderKey = key;
}
export function scheduleLutRender() {
  if (renderRaf) return;
  renderRaf = requestAnimationFrame(() => {
    renderRaf = 0;
    renderOverlays();
  });
}
let zoomRenderTimer = null;
function scheduleLutRenderDebounced() {
  clearTimeout(zoomRenderTimer);
  zoomRenderTimer = setTimeout(scheduleLutRender, 150);
}

/* Page renders replace the stage children, zoom/trim mutate
   styles, and variant upgrades swap img src in place — one
   observer covers all of it without touching the reader. Our own
   overlay insertions are ignored so they cannot loop. */
if (typeof MutationObserver !== 'undefined' && els.bookStage) {
  const observer = new MutationObserver((mutations) => {
    for (const mutation of mutations) {
      if (mutation.type === 'attributes') {
        if (mutation.target === els.bookStage) scheduleLutRenderDebounced();
        else if (mutation.target.tagName === 'IMG') scheduleLutRender();
      } else {
        const nodes = [...mutation.addedNodes, ...mutation.removedNodes];
        if (nodes.some((n) => !(n.classList
          && n.classList.contains('lut-overlay')))) {
          scheduleLutRender();
        }
      }
    }
  });
  observer.observe(els.bookStage, {
    childList: true, subtree: true,
    attributes: true, attributeFilter: ['style', 'src', 'class'],
  });
  els.bookStage.addEventListener('load', (e) => {
    if (e.target && e.target.tagName === 'IMG') scheduleLutRender();
  }, true);
  window.addEventListener('resize', scheduleLutRenderDebounced);
}

/* ---------- menu UI ---------- */
let optionsSignature = '';
export function syncLutUi() {
  const select = $('lutSelect');
  if (!select) return;
  const files = Array.isArray(settings.lutUserFiles)
    ? settings.lutUserFiles : [];
  const signature = [t('lut.none'), t('lut.preset.warm'), ...files].join('|');
  if (signature !== optionsSignature) {
    optionsSignature = signature;
    select.replaceChildren();
    const none = document.createElement('option');
    none.value = '';
    none.textContent = t('lut.none');
    select.appendChild(none);
    const presets = document.createElement('optgroup');
    presets.label = t('lut.presets');
    for (const id of ComicCore.LUT_PRESET_IDS) {
      const option = document.createElement('option');
      option.value = `preset:${id}`;
      option.textContent = t(`lut.preset.${id}`);
      presets.appendChild(option);
    }
    select.appendChild(presets);
    if (files.length) {
      const mine = document.createElement('optgroup');
      mine.label = t('lut.mine');
      for (const path of files) {
        const option = document.createElement('option');
        option.value = `file:${path}`;
        option.textContent = ComicCore.lutFileName(path);
        option.title = path;
        mine.appendChild(option);
      }
      select.appendChild(mine);
    }
  }
  select.value = settings.lutSelected || '';
  const enabled = $('lutEnabled');
  enabled.checked = !!settings.lutEnabled;
  enabled.disabled = !settings.lutSelected;
  const slider = $('lutStrength');
  if (document.activeElement !== slider) slider.value = settings.lutStrength;
  $('lutStrengthVal').textContent = settings.lutStrength;
  $('lutRemoveBtn').disabled = !String(settings.lutSelected || '')
    .startsWith('file:');
  const moreBtn = $('readerMoreBtn');
  if (moreBtn) {
    moreBtn.classList.toggle('has-lut',
      !!settings.lutEnabled && !!settings.lutSelected);
  }
  scheduleLutRender();
}

const lutEnabledEl = $('lutEnabled');
if (lutEnabledEl) {
  lutEnabledEl.addEventListener('change', () => {
    saveSettings({ lutEnabled: lutEnabledEl.checked });
  });
}
const lutSelectEl = $('lutSelect');
if (lutSelectEl) {
  lutSelectEl.addEventListener('change', () => {
    const value = lutSelectEl.value;
    if (failedKey && failedKey !== value) failedKey = '';
    saveSettings({ lutSelected: value, lutEnabled: !!value });
  });
}
let strengthSaveTimer = null;
const lutStrengthEl = $('lutStrength');
if (lutStrengthEl) {
  lutStrengthEl.addEventListener('input', () => {
    const value = Number(lutStrengthEl.value);
    $('lutStrengthVal').textContent = value;
    settings.lutStrength = value; // preview now, persist debounced
    scheduleLutRender();
    clearTimeout(strengthSaveTimer);
    strengthSaveTimer = setTimeout(
      () => saveSettings({ lutStrength: value }), 300);
  });
}
const lutLoadBtn = $('lutLoadBtn');
if (lutLoadBtn) {
  lutLoadBtn.addEventListener('click', async () => {
    const path = await window.viewer.openDialog('lut', t('lut.dialogTitle'))
      .catch(() => null);
    if (!path) return;
    try {
      // Validate before it joins the list; a bad file changes nothing.
      const text = await window.viewer.readLutFile(path);
      fileCache.set(path, ComicCore.parseCubeLut(text));
    } catch (err) {
      lutErrorToast(err);
      return;
    }
    failedKey = '';
    // Re-loading the selected file picks up on-disk edits.
    if (currentKey === `file:${path}`) {
      currentKey = '';
      currentLut = null;
      lutTextureKey = '';
    }
    const files = [path, ...(settings.lutUserFiles || [])
      .filter((p) => p.toLowerCase() !== path.toLowerCase())].slice(0, 32);
    saveSettings({
      lutUserFiles: files,
      lutSelected: `file:${path}`,
      lutEnabled: true,
    });
  });
}
const lutRemoveBtn = $('lutRemoveBtn');
if (lutRemoveBtn) {
  lutRemoveBtn.addEventListener('click', () => {
    const selected = String(settings.lutSelected || '');
    if (!selected.startsWith('file:')) return;
    const path = selected.slice(5);
    fileCache.delete(path);
    if (failedKey === selected) failedKey = '';
    saveSettings({
      lutUserFiles: (settings.lutUserFiles || [])
        .filter((p) => p.toLowerCase() !== path.toLowerCase()),
      lutSelected: '',
      lutEnabled: false,
    });
  });
}
syncLutUi();
