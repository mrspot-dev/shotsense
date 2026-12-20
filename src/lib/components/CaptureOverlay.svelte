<script lang="ts">
    import { captureState, resetCapture } from '$lib/stores/capture';
    import { settingsState } from '$lib/stores/settings';
    import { toasts } from '$lib/stores/toast';
    import { reportFault, faultTitle } from '$lib/faults';
    import { captureGuard, logCaptureTiming } from '$lib/captureGuard';
    import { IS_MAC } from '$lib/utils/platform';
    import { toOverlayRects, pickWindowAt, type WindowRect } from '$lib/utils/windowPick';
    import {
        toImageRect,
        toScreenPoint,
        storeRegion,
        restoreRegion,
        placeSizeLabel,
        type MonitorInfo,
        type Region,
    } from '$lib/utils/monitor';
    import {
        type Shape,
        type Tool,
        type TextShape,
        createArrow,
        createRect,
        createBlur,
        createText,
        arrowLength,
        removeLast,
        flattenOrder,
    } from '$lib/annotation';
    import { ANNOTATION_COLOR, drawShape } from '$lib/drawShape';
    import { sizeLabel, type ImagePrices } from '$lib/vision';
    import { clampWatchMinutes, watchBlurs } from '$lib/watch';
    import { get } from 'svelte/store';
    import { tick } from 'svelte';
    import { invoke } from '@tauri-apps/api/core';
    import { LogicalSize, PhysicalPosition } from '@tauri-apps/api/dpi';
    import { getCurrentWindow } from '@tauri-apps/api/window';

    let freezeFrame: string | null = null;
    let selecting = false;
    let confirming = false; // Feature 1: post-selection adjustment state
    // Window mode: hover a window, click to take its rectangle as the selection.
    let windowMode = false;
    let rawWindowRects: WindowRect[] = [];
    let hoveredWindow: WindowRect | null = null;
    let startX = 0;
    let startY = 0;
    let currentX = 0;
    let currentY = 0;
    let mouseX = 0;
    let mouseY = 0;
    let canvasEl: HTMLCanvasElement;
    let imgLoaded = false;
    let capturing = false;

    // Modifier keys
    let shiftHeld = false; // Feature 2: square constraint
    let altHeld = false;   // Feature 5: draw from center

    // Magnifier
    const MAGNIFIER_SIZE = 120;
    const ZOOM = 6;
    let magnifierCanvas: HTMLCanvasElement;
    let magnifierCtx: CanvasRenderingContext2D | null = null;
    let magnifierRafId: number | null = null;
    let pendingMagnifierX = 0;
    let pendingMagnifierY = 0;

    // Feature 3: color picker
    let cursorColor = '#000000';

    // Image price per million input tokens for Fast/Deep (Rust price table).
    // Without it the size label shows tokens only.
    let prices: ImagePrices | null = null;
    invoke<ImagePrices>('image_prices').then(p => (prices = p)).catch(() => {});

    // Feature 4: last region, remembered per monitor
    const LAST_REGION_KEY = 'shotsense-last-region';
    let hasLastRegion = false;

    // The captured monitor and the factor from overlay (CSS) px to its physical
    // pixels. Both are set in init() once the window sits on that monitor.
    let monitor: MonitorInfo = { x: 0, y: 0, width: 0, height: 0, scaleFactor: 1 };
    let scale = 1;

    // Annotation edit mode (Feature 1: annotate before sending)
    const TEXT_SIZE = 20;               // logical px
    const MIN_SHAPE = 5;                // min drag size (logical px) for rect/blur
    const MIN_ARROW = 10;               // min arrow length (logical px)
    let editing = false;
    let tool: Tool = 'arrow';
    let shapes: Shape[] = [];
    let drawing = false;
    let drawStartX = 0, drawStartY = 0; // region-local logical coords
    let drawCurX = 0, drawCurY = 0;
    let activeTextIndex: number | null = null;
    let annotationCanvas: HTMLCanvasElement;

    // The capture this overlay was opened for. Once the page gave up on it
    // (captureGuard: no freeze frame within 8 s) or a newer capture took over,
    // init() stops before touching the window again, so a late screenshot
    // never becomes a ghost overlay.
    const token = captureGuard.currentToken();
    const alive = () => token === null || captureGuard.isCurrent(token);
    let phaseStart = captureGuard.now();
    function endPhase(name: string) {
        const t = captureGuard.now();
        if (token !== null) captureGuard.phase(token, name, t - phaseStart);
        phaseStart = t;
    }
    /** Freeze frame shown or capture failed: stop the watchdog, log the time. */
    function endWatch(result: 'ok' | 'error') {
        const attempt = token === null ? null : captureGuard.finish(token);
        if (attempt) logCaptureTiming(attempt, result);
    }

    async function init() {
        const win = getCurrentWindow();
        // Hide window, capture full screen, show freeze-frame
        await win.hide();
        await new Promise(r => setTimeout(r, 150));
        endPhase('hide');

        let base64: string;
        try {
            const captured = await invoke<{ image: string; monitor: MonitorInfo; warmupMs?: number; rustMs?: number }>('capture_fullscreen');
            endPhase('capture_fullscreen');
            if (token !== null && captured.rustMs !== undefined) {
                captureGuard.phase(token, 'rust', captured.rustMs);
                captureGuard.phase(token, 'rust_warmup', captured.warmupMs ?? 0);
            }
            base64 = captured.image;
            monitor = captured.monitor;
        } catch (err) {
            console.error('[CaptureOverlay] capture_fullscreen FAILED:', err);
            // Already given up on: the page reset everything and said so.
            if (!alive()) return;
            endPhase('capture_fullscreen');
            endWatch('error');
            await cleanupCapture();
            reportFault('capture', faultTitle('The screenshot failed', err), 'capture-again');
            const errWin = getCurrentWindow();
            await errWin.setSkipTaskbar(false);
            await errWin.setSize(new LogicalSize(420, 80));
            await errWin.center();
            await errWin.show();
            setTimeout(async () => {
                await errWin.setSkipTaskbar(true);
                await errWin.hide();
            }, 3000);
            return;
        }
        if (!alive()) return;

        // Move the still-hidden window onto the captured monitor. Fullscreen
        // covers whichever monitor the window is on, so this decides where the
        // overlay appears.
        await win.setPosition(new PhysicalPosition(monitor.x, monitor.y));

        // Collect window rectangles while our own overlay is still hidden —
        // once it is shown fullscreen it would be the topmost window in the list.
        try {
            rawWindowRects = await invoke<WindowRect[]>('list_window_rects');
        } catch {
            rawWindowRects = [];
        }
        if (!alive()) return;

        // Show window fullscreen FIRST so 100vw/100vh resolve to real values.
        // Simple fullscreen: on macOS the native one is an animated Space switch,
        // and leaving it after hide() puts the window back on screen (white, at
        // its old size). Other platforms fall back to setFullscreen.
        await win.setSimpleFullscreen(true);
        await win.setAlwaysOnTop(true);
        // Small delay to let OS apply fullscreen before showing (prevents flash at small size)
        await new Promise(r => setTimeout(r, 30));
        if (!alive()) return;
        await win.show();
        if (!alive()) return;
        await win.setFocus();

        // Wait one frame for layout to settle
        await new Promise(r => requestAnimationFrame(r));

        scale = await settledScale(monitor.scaleFactor);
        if (!alive()) return;
        endPhase('show');
        hasLastRegion = lastRegion() !== null;

        // Store base64 for later API use
        freezeFrame = base64;

        // Load image via Blob URL (avoids embedding huge base64 in DOM)
        try {
            const bytes = Uint8Array.from(atob(base64), c => c.charCodeAt(0));
            const blob = new Blob([bytes], { type: 'image/png' });
            const blobUrl = URL.createObjectURL(blob);

            const img = new Image();
            await new Promise<void>((resolve, reject) => {
                img.onload = () => resolve();
                img.onerror = () => reject(new Error('Failed to decode screenshot'));
                img.src = blobUrl;
            });

            URL.revokeObjectURL(blobUrl);
            if (!alive()) return;
            loadImageToCanvas(img);
            if (imgLoaded) {
                endPhase('decode_draw');
                endWatch('ok');
            }
        } catch (err) {
            console.error('[CaptureOverlay] freeze-frame load FAILED:', err);
            if (!alive()) return;
            endWatch('error');
            await cleanupCapture();
        }
    }

    // WebView2 picks up a new monitor's DPI asynchronously after the window
    // moved. Wait (bounded) for devicePixelRatio to reach the captured
    // monitor's scale. devicePixelRatio is what maps overlay px onto the
    // window's physical pixels, and the window covers the monitor exactly,
    // so it is the factor every conversion uses.
    async function settledScale(expected: number): Promise<number> {
        for (let i = 0; i < 20 && Math.abs((window.devicePixelRatio || 1) - expected) > 0.01; i++) {
            await new Promise(r => setTimeout(r, 25));
        }
        return window.devicePixelRatio || 1;
    }

    function lastRegion(): Region | null {
        try {
            return restoreRegion(JSON.parse(localStorage.getItem(LAST_REGION_KEY) ?? 'null'), monitor, scale);
        } catch {
            return null;
        }
    }

    function rememberRegion(r: Region) {
        localStorage.setItem(LAST_REGION_KEY, JSON.stringify(storeRegion(r, monitor, scale)));
        hasLastRegion = true;
    }

    function loadImageToCanvas(img: HTMLImageElement) {
        if (!img.naturalWidth || !img.naturalHeight) {
            console.error('Freeze-frame image has 0 dimensions');
            endWatch('error');
            cleanupCapture();
            return;
        }
        canvasEl.width = img.naturalWidth;
        canvasEl.height = img.naturalHeight;
        // willReadFrequently: force software rendering to avoid GPU driver crashes
        const ctx = canvasEl.getContext('2d', { willReadFrequently: true });
        if (!ctx) {
            console.error('Failed to get canvas 2d context');
            endWatch('error');
            cleanupCapture();
            return;
        }
        ctx.drawImage(img, 0, 0);
        imgLoaded = true;
    }

    // Compute selection rect respecting modifiers
    function computeRect(sx: number, sy: number, cx: number, cy: number): { x: number; y: number; w: number; h: number } {
        if (altHeld) {
            // Feature 5: draw from center — startX/Y is the center point
            let halfW = Math.abs(cx - sx);
            let halfH = Math.abs(cy - sy);

            if (shiftHeld) {
                // Square + center: use smaller half as both
                const half = Math.min(halfW, halfH);
                halfW = half;
                halfH = half;
            }

            // Clamp to viewport
            const x = Math.max(0, sx - halfW);
            const y = Math.max(0, sy - halfH);
            const w = Math.min(halfW * 2, window.innerWidth - x);
            const h = Math.min(halfH * 2, window.innerHeight - y);
            return { x, y, w, h };
        }

        if (shiftHeld) {
            // Feature 2: square constraint
            const rawW = Math.abs(cx - sx);
            const rawH = Math.abs(cy - sy);
            const side = Math.min(rawW, rawH);
            return {
                x: cx >= sx ? sx : sx - side,
                y: cy >= sy ? sy : sy - side,
                w: side,
                h: side,
            };
        }

        // Default: corner-to-corner
        return {
            x: Math.min(sx, cx),
            y: Math.min(sy, cy),
            w: Math.abs(cx - sx),
            h: Math.abs(cy - sy),
        };
    }

    function onMouseDown(e: MouseEvent) {
        if (!imgLoaded) return;

        // Window mode: a single click takes the hovered window as the selection.
        if (windowMode) {
            if (hoveredWindow) acceptWindow(hoveredWindow);
            return;
        }

        // Edit mode: draw annotations instead of starting a new selection
        if (editing) {
            startDrawing(e);
            return;
        }

        // If confirming, start a new selection instead — drop any annotations
        // from the previous region so they can't leak onto the new one
        if (confirming) {
            confirming = false;
            shapes = [];
            activeTextIndex = null;
        }

        selecting = true;
        shiftHeld = e.shiftKey;
        altHeld = e.altKey;
        startX = e.clientX;
        startY = e.clientY;
        currentX = e.clientX;
        currentY = e.clientY;
    }

    function onMouseMove(e: MouseEvent) {
        mouseX = e.clientX;
        mouseY = e.clientY;
        shiftHeld = e.shiftKey;
        altHeld = e.altKey;

        // Window mode: track the window under the cursor, skip the magnifier.
        if (windowMode) {
            hoveredWindow = pickWindowAt(windowRects, e.clientX, e.clientY);
            return;
        }

        // Edit mode: update the in-progress annotation, skip the magnifier
        if (editing) {
            if (drawing && rect) {
                drawCurX = Math.max(0, Math.min(e.clientX - rect.x, rect.w));
                drawCurY = Math.max(0, Math.min(e.clientY - rect.y, rect.h));
                renderAnnotations();
            }
            return;
        }

        if (selecting) {
            currentX = e.clientX;
            currentY = e.clientY;
        }

        // Update magnifier (throttled via rAF)
        if (imgLoaded && magnifierCanvas) {
            pendingMagnifierX = e.clientX;
            pendingMagnifierY = e.clientY;
            if (magnifierRafId === null) {
                magnifierRafId = requestAnimationFrame(drawMagnifier);
            }
        }
    }

    function drawMagnifier() {
        magnifierRafId = null;

        // Guard: ensure source canvas has valid dimensions
        if (!canvasEl || canvasEl.width === 0 || canvasEl.height === 0) return;
        if (!magnifierCanvas) return;

        try {
            // Initialize magnifier context once with willReadFrequently
            // This forces software rendering — avoids GPU driver crashes on getImageData
            if (!magnifierCtx) {
                magnifierCanvas.width = MAGNIFIER_SIZE;
                magnifierCanvas.height = MAGNIFIER_SIZE;
                magnifierCtx = magnifierCanvas.getContext('2d', { willReadFrequently: true });
                if (!magnifierCtx) return;
            }

            const ctx = magnifierCtx;
            const dpr = scale;
            const srcSize = MAGNIFIER_SIZE / ZOOM;

            // Scale mouse coords to native canvas resolution
            const sx = pendingMagnifierX * dpr;
            const sy = pendingMagnifierY * dpr;
            const ss = srcSize * dpr;

            // Clamp source rect to canvas bounds
            const srcX = Math.max(0, Math.min(sx - ss / 2, canvasEl.width - 1));
            const srcY = Math.max(0, Math.min(sy - ss / 2, canvasEl.height - 1));
            const srcW = Math.max(1, Math.min(ss, canvasEl.width - srcX));
            const srcH = Math.max(1, Math.min(ss, canvasEl.height - srcY));

            // Clear previous frame
            ctx.clearRect(0, 0, MAGNIFIER_SIZE, MAGNIFIER_SIZE);

            // Draw zoomed portion from freeze-frame canvas
            ctx.imageSmoothingEnabled = false;
            ctx.drawImage(
                canvasEl,
                srcX, srcY, srcW, srcH,
                0, 0, MAGNIFIER_SIZE, MAGNIFIER_SIZE
            );

            // Feature 3: read center pixel color (cheap on software-backed canvas)
            const pixelData = ctx.getImageData(MAGNIFIER_SIZE / 2, MAGNIFIER_SIZE / 2, 1, 1).data;
            cursorColor = '#' + [pixelData[0], pixelData[1], pixelData[2]]
                .map(c => c.toString(16).padStart(2, '0')).join('');

            // Crosshair
            ctx.strokeStyle = 'rgba(255,255,255,0.6)';
            ctx.lineWidth = 1;
            ctx.beginPath();
            ctx.moveTo(MAGNIFIER_SIZE / 2, 0);
            ctx.lineTo(MAGNIFIER_SIZE / 2, MAGNIFIER_SIZE);
            ctx.moveTo(0, MAGNIFIER_SIZE / 2);
            ctx.lineTo(MAGNIFIER_SIZE, MAGNIFIER_SIZE / 2);
            ctx.stroke();

            // Border
            ctx.strokeStyle = 'rgba(255,255,255,0.3)';
            ctx.lineWidth = 2;
            ctx.strokeRect(0, 0, MAGNIFIER_SIZE, MAGNIFIER_SIZE);
        } catch (err) {
            console.error('Magnifier draw error:', err);
        }
    }

    // Magnifier position: opposite corner during selection/confirming, or near cursor otherwise
    function getMagnifierPosition(mx: number, my: number) {
        const pad = 20;
        const w = window.innerWidth;
        const h = window.innerHeight;

        if (selecting || confirming) {
            const inRightHalf = mx > w / 2;
            const inBottomHalf = my > h / 2;
            return {
                left: inRightHalf ? pad : w - MAGNIFIER_SIZE - pad,
                top: inBottomHalf ? pad : h - MAGNIFIER_SIZE - pad,
            };
        }

        // Default: follow cursor with smart edge avoidance
        return {
            left: mx + pad + MAGNIFIER_SIZE > w ? mx - MAGNIFIER_SIZE - pad : mx + pad,
            top: my + pad + MAGNIFIER_SIZE > h ? my - MAGNIFIER_SIZE - pad : my + pad,
        };
    }

    /// Take a window rectangle as the selection, landing in the same confirming
    /// state a manual drag produces so arrow-key nudging and annotation work.
    function acceptWindow(w: WindowRect) {
        startX = w.x;
        startY = w.y;
        currentX = w.x + w.width;
        currentY = w.y + w.height;
        shiftHeld = false;
        altHeld = false;
        windowMode = false;
        hoveredWindow = null;
        confirming = true;
    }

    async function onMouseUp() {
        // Edit mode: commit the drawn annotation
        if (editing) {
            finishDrawing();
            return;
        }

        if (!selecting || capturing) return;
        selecting = false;

        const r = computeRect(startX, startY, currentX, currentY);
        if (r.w < 10 || r.h < 10) return;

        // Feature 1: enter confirming state instead of immediate capture
        // Snap startX/Y and currentX/Y to the computed rect so arrow keys work correctly
        startX = r.x;
        startY = r.y;
        currentX = r.x + r.w;
        currentY = r.y + r.h;
        // Reset modifiers so confirming state shows the plain rect
        shiftHeld = false;
        altHeld = false;
        confirming = true;
    }

    async function onDoubleClick() {
        // Skip when confirming/editing too: those states carry a crop + annotations,
        // and a fullscreen capture here would silently drop them (incl. blur redaction).
        if (capturing || editing || confirming) return;
        // Fullscreen capture — use entire freeze-frame
        await finishCapture(null);
    }

    // Crop the region from the freeze-frame and flatten any annotations into it,
    // producing base64 PNG exactly like the original crop path. Shared by all
    // three exits so annotations apply identically to Claude / save / clipboard.
    function renderRegionToBase64(rect: { x: number; y: number; w: number; h: number }): string {
        // Crop directly from the freeze-frame canvas (no second screen capture!)
        const { x: cropX, y: cropY, w: cropW, h: cropH } = toImageRect(rect, scale, canvasEl.width, canvasEl.height);

        const cropCanvas = document.createElement('canvas');
        cropCanvas.width = cropW;
        cropCanvas.height = cropH;
        const cropCtx = cropCanvas.getContext('2d', { willReadFrequently: true });
        if (!cropCtx) throw new Error('Failed to get crop canvas context');
        cropCtx.drawImage(canvasEl, cropX, cropY, cropW, cropH, 0, 0, cropW, cropH);

        // Flatten annotations. Insertion order lets each blur sample and destroy
        // whatever is already on the crop canvas (base image + prior shapes).
        for (const shape of flattenOrder(shapes)) {
            drawShape(cropCtx, shape, scale, cropCanvas, 0, 0);
        }

        // Convert to base64 PNG (strip data URL prefix)
        return cropCanvas.toDataURL('image/png').split(',')[1];
    }

    // Redraw the live annotation overlay (committed shapes + the in-progress one).
    function renderAnnotations() {
        if (!annotationCanvas) return;
        const ctx = annotationCanvas.getContext('2d', { willReadFrequently: true });
        if (!ctx || !rect) return;
        const dpr = scale;
        const offX = Math.round(rect.x * dpr);
        const offY = Math.round(rect.y * dpr);
        ctx.clearRect(0, 0, annotationCanvas.width, annotationCanvas.height);

        shapes.forEach((shape, i) => {
            if (shape.type === 'text' && i === activeTextIndex) {
                // Show a caret while typing so an empty box is still visible.
                drawShape(ctx, { ...shape, text: shape.text + '|' }, dpr, canvasEl, offX, offY);
            } else {
                drawShape(ctx, shape, dpr, canvasEl, offX, offY);
            }
        });

        // Preview of the shape currently being dragged.
        if (drawing) {
            if (tool === 'arrow' && arrowLength(createArrow(drawStartX, drawStartY, drawCurX, drawCurY, ANNOTATION_COLOR)) >= 1) {
                drawShape(ctx, createArrow(drawStartX, drawStartY, drawCurX, drawCurY, ANNOTATION_COLOR), dpr, canvasEl, offX, offY);
            } else if (tool === 'rect') {
                drawShape(ctx, createRect(drawStartX, drawStartY, drawCurX, drawCurY, ANNOTATION_COLOR), dpr, canvasEl, offX, offY);
            } else if (tool === 'blur') {
                drawShape(ctx, createBlur(drawStartX, drawStartY, drawCurX, drawCurY), dpr, canvasEl, offX, offY);
            }
        }
    }

    function sizeAndRenderAnnotations() {
        if (!annotationCanvas || !rect) return;
        const dpr = scale;
        annotationCanvas.width = Math.max(1, Math.round(rect.w * dpr));
        annotationCanvas.height = Math.max(1, Math.round(rect.h * dpr));
        renderAnnotations();
    }

    async function enterEditMode() {
        editing = true;
        tool = 'arrow';
        await tick(); // wait for the annotation canvas to mount
        sizeAndRenderAnnotations();
    }

    function exitEditMode() {
        commitActiveText();
        drawing = false;
        editing = false;
    }

    function undoShape() {
        if (activeTextIndex !== null) {
            // Undo mid-typing drops the text being edited.
            commitActiveText();
            return;
        }
        shapes = removeLast(shapes);
        renderAnnotations();
    }

    function commitActiveText() {
        if (activeTextIndex === null) return;
        const s = shapes[activeTextIndex] as TextShape | undefined;
        if (s && s.text.length === 0) {
            shapes = shapes.filter((_, i) => i !== activeTextIndex);
        }
        activeTextIndex = null;
        renderAnnotations();
    }

    function handleTextKey(e: KeyboardEvent) {
        if (activeTextIndex === null) return;
        const s = shapes[activeTextIndex] as TextShape;
        if (e.key === 'Enter' || e.key === 'Escape') {
            e.preventDefault();
            commitActiveText();
        } else if (e.key === 'Backspace') {
            e.preventDefault();
            s.text = s.text.slice(0, -1);
            shapes = [...shapes];
            renderAnnotations();
        } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
            e.preventDefault();
            s.text += e.key;
            shapes = [...shapes];
            renderAnnotations();
        }
    }

    function startDrawing(e: MouseEvent) {
        if (!rect) return;
        const rx = Math.max(0, Math.min(e.clientX - rect.x, rect.w));
        const ry = Math.max(0, Math.min(e.clientY - rect.y, rect.h));

        if (tool === 'text') {
            commitActiveText();
            shapes = [...shapes, createText(rx, ry, ANNOTATION_COLOR, TEXT_SIZE)];
            activeTextIndex = shapes.length - 1;
            renderAnnotations();
            return;
        }

        drawing = true;
        drawStartX = rx;
        drawStartY = ry;
        drawCurX = rx;
        drawCurY = ry;
    }

    // Shift all annotations by a region-local delta so they stay glued to the same
    // screen pixels when the crop rect is nudged (arrow keys) after annotating.
    function translateShapes(dx: number, dy: number) {
        if (shapes.length === 0) return;
        shapes = shapes.map((s) =>
            s.type === 'arrow'
                ? { ...s, x1: s.x1 + dx, y1: s.y1 + dy, x2: s.x2 + dx, y2: s.y2 + dy }
                : { ...s, x: s.x + dx, y: s.y + dy },
        );
    }

    function finishDrawing() {
        if (!drawing) return;
        drawing = false;
        if (tool === 'arrow') {
            const arrow = createArrow(drawStartX, drawStartY, drawCurX, drawCurY, ANNOTATION_COLOR);
            if (arrowLength(arrow) >= MIN_ARROW) shapes = [...shapes, arrow];
        } else if (tool === 'rect') {
            const r = createRect(drawStartX, drawStartY, drawCurX, drawCurY, ANNOTATION_COLOR);
            if (r.w >= MIN_SHAPE && r.h >= MIN_SHAPE) shapes = [...shapes, r];
        } else if (tool === 'blur') {
            const b = createBlur(drawStartX, drawStartY, drawCurX, drawCurY);
            if (b.w >= MIN_SHAPE && b.h >= MIN_SHAPE) shapes = [...shapes, b];
        }
        renderAnnotations();
    }

    async function finishCapture(rect: { x: number; y: number; w: number; h: number } | null) {
        capturing = true;

        // Feature 4: save last region
        if (rect) rememberRegion(rect);

        try {
            let screenshot: string;

            if (rect) {
                screenshot = renderRegionToBase64(rect);
            } else {
                // Use the full freeze-frame
                screenshot = freezeFrame!;
            }

            captureState.update(s => ({ ...s, active: false, screenshot }));
        } catch (err) {
            console.error('Capture failed:', err);
            await cleanupCapture();
        }
    }

    /// D: send this capture together with the previous screenshot (the one the
    /// conversation brought along, else the latest in history) for a
    /// "what changed?" comparison. Without an earlier screenshot the overlay
    /// stays open with a message, so no half-empty request goes out.
    async function finishCompare(rect: { x: number; y: number; w: number; h: number } | null) {
        capturing = true;

        let previous = get(captureState).compareBase;
        if (!previous) {
            try {
                previous = await invoke<string | null>('get_latest_image');
            } catch (err) {
                console.error('Loading the previous screenshot failed:', err);
                toasts.show(`Could not read the history: ${err}`, 'error');
                capturing = false;
                return;
            }
        }
        if (!previous) {
            toasts.show('Nothing to compare yet: Diff needs an earlier screenshot in History', 'error');
            capturing = false;
            return;
        }

        if (rect) rememberRegion(rect);

        try {
            const screenshot = rect ? renderRegionToBase64(rect) : freezeFrame!;
            captureState.update(s => ({ ...s, active: false, screenshot, compareWith: previous }));
        } catch (err) {
            console.error('Compare capture failed:', err);
            await cleanupCapture();
        }
    }

    /// Local text extraction. Runs on the machine, so it costs nothing and
    /// works offline — the Claude-backed template on shortcut 5 stays for
    /// handwriting and anything the engine cannot read.
    async function finishExtractText(rect: { x: number; y: number; w: number; h: number } | null) {
        capturing = true;

        if (rect) rememberRegion(rect);

        try {
            const screenshot = rect ? renderRegionToBase64(rect) : freezeFrame!;
            const text = await invoke<string>('extract_text', { screenshotBase64: screenshot });

            if (!text.trim()) {
                toasts.show('No text found in that region', 'error');
            } else {
                await invoke('copy_text_to_clipboard', { text });
                const lines = text.split('\n').length;
                toasts.show(
                    `${IS_MAC ? 'Cmd' : 'Ctrl'}+V to paste ${text.length} characters (${lines} lines)`,
                    'success',
                );
            }
        } catch (err) {
            console.error('Text extraction failed:', err);
            toasts.show(typeof err === 'string' ? err : 'Text extraction failed', 'error');
        }

        await cleanupCapture();
    }

    async function finishClipboardOnly(rect: { x: number; y: number; w: number; h: number } | null) {
        capturing = true;

        if (rect) rememberRegion(rect);

        try {
            let screenshot: string;

            if (rect) {
                screenshot = renderRegionToBase64(rect);
            } else {
                screenshot = freezeFrame!;
            }

            const savedPath = await invoke<string>('copy_path_to_clipboard', { screenshotBase64: screenshot });
            toasts.show(`${IS_MAC ? 'Cmd' : 'Ctrl'}+V to paste path: ${savedPath}`, 'success');
        } catch (err) {
            reportFault('clipboard-path', faultTitle('The screenshot path could not be copied to the clipboard', err), 'capture-again');
        }

        await cleanupCapture();
    }

    async function finishSaveToDisk(rect: { x: number; y: number; w: number; h: number } | null) {
        capturing = true;

        if (rect) rememberRegion(rect);

        try {
            let screenshot: string;

            if (rect) {
                screenshot = renderRegionToBase64(rect);
            } else {
                screenshot = freezeFrame!;
            }

            const settings = get(settingsState);
            const dirPath = settings.screenshotPath || '';
            const savedPath = await invoke<string>('save_screenshot', {
                screenshotBase64: screenshot,
                dirPath,
            });
            const filename = savedPath.split(/[/\\]/).pop();
            toasts.show(`Saved: ${filename}`, 'success');
        } catch (err) {
            console.error('Save to disk failed:', err);
            toasts.show(`Save failed: ${err}`, 'error');
        }

        await cleanupCapture();
    }

    /// X: watch this region. Rust captures it again every few minutes and only
    /// a real change goes to Claude (watch.rs). The overlay closes first, so
    /// the baseline never shows it; with all watch slots taken it stays open.
    /// Areas blurred with E stay blurred in every watch capture.
    async function startWatch(rect: { x: number; y: number; w: number; h: number } | null) {
        if (!rect) return;
        capturing = true;
        try {
            const free = await invoke<number>('watch_slots');
            if (free <= 0) {
                toasts.show('Already watching 3 regions. Stop one in the tray first', 'error');
                capturing = false;
                return;
            }
        } catch (err) {
            toasts.show(faultTitle('The watch could not start', err), 'error');
            capturing = false;
            return;
        }

        const area = toImageRect(rect, scale, canvasEl.width, canvasEl.height);
        const blurs = watchBlurs(shapes, scale);
        rememberRegion(rect);
        await cleanupCapture();
        try {
            await invoke('start_watch', {
                region: { monitorX: monitor.x, monitorY: monitor.y, x: area.x, y: area.y, width: area.w, height: area.h },
                intervalMinutes: clampWatchMinutes(get(settingsState).watchMinutes),
                blurs,
            });
        } catch (err) {
            reportFault('watch', faultTitle('The watch could not start', err), 'capture-again');
        }
    }

    async function cleanupCapture() {
        resetCapture();
        const win = getCurrentWindow();
        // Hide FIRST to avoid visible size-change flash when exiting fullscreen
        await win.hide();
        await win.setSimpleFullscreen(false);
        await win.setAlwaysOnTop(false);
    }

    function onKeyDown(e: KeyboardEvent) {
        shiftHeld = e.shiftKey;
        altHeld = e.altKey;

        // Edit mode: while typing a text annotation, keys go into the text
        if (editing && activeTextIndex !== null) {
            handleTextKey(e);
            return;
        }

        if (e.key === 'Escape') {
            if (windowMode) {
                // Leave window mode but stay in the overlay — Escape only
                // cancels the capture once there is nothing else to back out of.
                windowMode = false;
                hoveredWindow = null;
            } else if (editing) {
                // Leave edit mode first, then Escape cancels capture as before
                exitEditMode();
            } else if (confirming) {
                // Cancel confirmation, go back to idle capture state
                confirming = false;
                startX = startY = currentX = currentY = 0;
                shapes = [];
                activeTextIndex = null;
            } else {
                cleanupCapture();
            }
            return;
        }

        // Edit mode: tool selection, undo, and the three exits
        if (editing && !capturing) {
            if ((e.ctrlKey || e.metaKey) && (e.key === 'z' || e.key === 'Z')) {
                e.preventDefault();
                undoShape();
                return;
            }
            if (e.key === 'a' || e.key === 'A') { e.preventDefault(); tool = 'arrow'; return; }
            if (e.key === 'r' || e.key === 'R') { e.preventDefault(); tool = 'rect'; return; }
            if (e.key === 't' || e.key === 'T') { e.preventDefault(); tool = 'text'; return; }
            if (e.key === 'b' || e.key === 'B') { e.preventDefault(); tool = 'blur'; return; }
            if (e.key === 'e' || e.key === 'E') { e.preventDefault(); exitEditMode(); return; }
            // Use the displayed `rect` — never recompute here, or a modifier key held
            // at exit time (Shift/Alt set at the top of onKeyDown) would silently crop
            // a different rectangle than the one the annotations were positioned against.
            if (e.key === 'Enter') {
                e.preventDefault();
                finishCapture(rect);
                return;
            }
            if (e.key === 's' || e.key === 'S') {
                e.preventDefault();
                finishSaveToDisk(rect);
                return;
            }
            if (e.key === 'c' || e.key === 'C') {
                e.preventDefault();
                finishClipboardOnly(rect);
                return;
            }
            if (e.key === 'd' || e.key === 'D') {
                e.preventDefault();
                finishCompare(rect);
                return;
            }
            return; // swallow other keys while editing
        }

        // Feature 1: arrow key fine-tuning in confirming state
        if (confirming && !capturing) {
            // E enters annotation edit mode
            if (e.key === 'e' || e.key === 'E') {
                e.preventDefault();
                enterEditMode();
                return;
            }

            const step = e.shiftKey ? 10 : 1;

            // Nudge the crop origin, and translate any annotations by the opposite
            // delta so they stay glued to the same screen pixels (otherwise the crop
            // moves out from under a blur and un-redacts the content beneath it).
            if (e.key === 'ArrowLeft') {
                e.preventDefault();
                startX -= step;
                currentX -= step;
                translateShapes(step, 0);
            } else if (e.key === 'ArrowRight') {
                e.preventDefault();
                startX += step;
                currentX += step;
                translateShapes(-step, 0);
            } else if (e.key === 'ArrowUp') {
                e.preventDefault();
                startY -= step;
                currentY -= step;
                translateShapes(0, step);
            } else if (e.key === 'ArrowDown') {
                e.preventDefault();
                startY += step;
                currentY += step;
                translateShapes(0, -step);
            } else if (e.key === 'Enter') {
                e.preventDefault();
                finishCapture(rect);
            } else if (e.key === 'c' || e.key === 'C') {
                e.preventDefault();
                finishClipboardOnly(rect);
            } else if (e.key === 's' || e.key === 'S') {
                e.preventDefault();
                finishSaveToDisk(rect);
            } else if (e.key === 't' || e.key === 'T') {
                e.preventDefault();
                finishExtractText(rect);
            } else if (e.key === 'd' || e.key === 'D') {
                e.preventDefault();
                finishCompare(rect);
            } else if (e.key === 'x' || e.key === 'X') {
                e.preventDefault();
                startWatch(rect);
            }
            return;
        }

        if (e.key === 'Enter' && imgLoaded && !capturing) {
            finishCapture(null);
            return;
        }

        // D = compare with the previous screenshot; no selection means the
        // full screen, like Enter.
        if ((e.key === 'd' || e.key === 'D') && imgLoaded && !capturing && !selecting) {
            finishCompare(null);
            return;
        }

        // C = clipboard only (no Claude API)
        if ((e.key === 'c' || e.key === 'C') && imgLoaded && !capturing && !selecting) {
            finishClipboardOnly(null);
            return;
        }

        // T = extract text locally (no API call)
        if ((e.key === 't' || e.key === 'T') && imgLoaded && !capturing && !selecting) {
            finishExtractText(null);
            return;
        }

        // S = save to disk (no Claude API)
        if ((e.key === 's' || e.key === 'S') && imgLoaded && !capturing && !selecting) {
            finishSaveToDisk(null);
            return;
        }

        // Feature 4: R to repeat last region
        // Window mode is only offered when there is something to offer, so the
        // key stays consistent with the hint bar instead of feeling dead.
        if ((e.key === 'w' || e.key === 'W') && imgLoaded && !capturing && !selecting && !confirming && !editing) {
            e.preventDefault();
            if (!windowRects.length) return;
            windowMode = !windowMode;
            hoveredWindow = windowMode ? pickWindowAt(windowRects, mouseX, mouseY) : null;
            return;
        }

        if ((e.key === 'r' || e.key === 'R') && imgLoaded && !capturing && !selecting && !confirming) {
            // A region from another monitor counts as none, like a first run.
            const lastRect = lastRegion();
            if (lastRect) finishCapture(lastRect);
        }
    }

    function onKeyUp(e: KeyboardEvent) {
        shiftHeld = e.shiftKey;
        altHeld = e.altKey;
    }

    // Reactive rect: visible during both selecting and confirming. Only the live drag
    // honours Shift/Alt modifiers; once confirming (incl. edit mode) the rect is a plain
    // corner rect so a stray modifier can't reshape the crop the annotations sit on.
    $: rect = selecting
        ? computeRect(startX, startY, currentX, currentY)
        : confirming
          ? { x: Math.min(startX, currentX), y: Math.min(startY, currentY), w: Math.abs(currentX - startX), h: Math.abs(currentY - startY) }
          : null;
    $: magnifierPos = getMagnifierPosition(mouseX, mouseY);
    // Coordinate label: physical virtual-desktop position of the region corner.
    $: screenPos = rect ? toScreenPoint(rect.x, rect.y, monitor, scale) : null;
    // Size label: the crop in image pixels, what Claude sees of it and its price.
    $: cropSize = rect && imgLoaded ? toImageRect(rect, scale, canvasEl.width, canvasEl.height) : null;
    $: selectionLabel = cropSize ? sizeLabel(cropSize.w, cropSize.h, prices) : '';
    // The size label stays fully on screen (it grew with the price text).
    let viewW = 0;
    let viewH = 0;
    let labelW = 0;
    let labelH = 0;
    $: labelPos = rect ? placeSizeLabel(rect, { w: labelW, h: labelH }, { w: viewW, h: viewH }) : null;
    // Enter without a selection sends the whole freeze-frame.
    $: fullLabel = imgLoaded ? sizeLabel(canvasEl.width, canvasEl.height, prices) : '';

    // Window rects arrive in physical virtual-desktop pixels. The canvas is the
    // freeze-frame itself, so its own size is the honest bound to clip against.
    $: windowRects = imgLoaded && canvasEl
        ? toOverlayRects(rawWindowRects, monitor, scale, canvasEl.width / scale, canvasEl.height / scale)
        : [];

    // Modifier indicator text
    $: modifierHint = shiftHeld && altHeld ? '■ Square + Center'
        : shiftHeld ? '■ Square'
        : altHeld ? '⊕ From Center'
        : '';

    // Start capture on mount
    init();
</script>

<svelte:window on:keydown={onKeyDown} on:keyup={onKeyUp} bind:innerWidth={viewW} bind:innerHeight={viewH} />

<div
    class="overlay"
    on:mousedown={onMouseDown}
    on:mousemove={onMouseMove}
    on:mouseup={onMouseUp}
    on:dblclick={onDoubleClick}
    role="button"
    tabindex="-1"
>
    <!-- Freeze-frame background -->
    <canvas bind:this={canvasEl} class="freeze-canvas"></canvas>

    {#if imgLoaded}
        {#if windowMode && hoveredWindow}
            <div
                class="window-highlight"
                style="left: {hoveredWindow.x}px; top: {hoveredWindow.y}px; width: {hoveredWindow.width}px; height: {hoveredWindow.height}px"
            >
                <span class="window-title">{hoveredWindow.title}</span>
            </div>
        {/if}

        {#if rect && rect.w > 0 && rect.h > 0}
            <!-- Dimmed regions around selection -->
            <div class="dim dim-top" style="height: {rect.y}px"></div>
            <div class="dim dim-bottom" style="top: {rect.y + rect.h}px; height: calc(100vh - {rect.y + rect.h}px)"></div>
            <div class="dim dim-left" style="top: {rect.y}px; height: {rect.h}px; width: {rect.x}px"></div>
            <div class="dim dim-right" style="top: {rect.y}px; height: {rect.h}px; left: {rect.x + rect.w}px; width: calc(100vw - {rect.x + rect.w}px)"></div>

            <!-- Selection border -->
            <div
                class="selection"
                class:confirming={confirming && !editing}
                style="left: {rect.x}px; top: {rect.y}px; width: {rect.w}px; height: {rect.h}px"
            >
                <!-- Corner handles -->
                <div class="corner tl"></div>
                <div class="corner tr"></div>
                <div class="corner bl"></div>
                <div class="corner br"></div>

                <!-- Coordinates -->
                <span class="coordinates">
                    {screenPos?.x}, {screenPos?.y}
                </span>
            </div>

            <!-- Dimensions: outside the selection so it can be kept on screen -->
            <span
                class="dimensions"
                bind:offsetWidth={labelW}
                bind:offsetHeight={labelH}
                style="left: {labelPos?.left ?? 0}px; top: {labelPos?.top ?? 0}px"
            >
                {selectionLabel}
                {#if modifierHint}
                    <span class="modifier-badge">{modifierHint}</span>
                {/if}
            </span>

            <!-- Annotation layer: transparent canvas over the frozen region -->
            {#if editing}
                <canvas
                    bind:this={annotationCanvas}
                    class="annotation-canvas"
                    style="left: {rect.x}px; top: {rect.y}px; width: {rect.w}px; height: {rect.h}px"
                ></canvas>
            {/if}
        {:else}
            <div class="dim dim-full"></div>

            <!-- Crosshair guide lines (before selection) -->
            {#if !selecting && !confirming}
                <div class="crosshair-h" style="top: {mouseY}px"></div>
                <div class="crosshair-v" style="left: {mouseX}px"></div>
                {#if !windowMode}
                    <div class="full-size">Enter = whole screen · {fullLabel}</div>
                {/if}
            {/if}
        {/if}

        <!-- Magnifier (always visible when image loaded) -->
        <canvas
            bind:this={magnifierCanvas}
            class="magnifier"
            style="left: {magnifierPos.left}px; top: {magnifierPos.top}px; width: {MAGNIFIER_SIZE}px; height: {MAGNIFIER_SIZE}px"
        ></canvas>

        <!-- Feature 3: color label below magnifier -->
        <div
            class="color-label"
            style="left: {magnifierPos.left}px; top: {magnifierPos.top + MAGNIFIER_SIZE + 4}px"
        >
            <span class="color-swatch" style="background: {cursorColor}"></span>
            {cursorColor.toUpperCase()}
        </div>

        <!-- Contextual hint -->
        <div class="hint">
            {#if editing}
                <kbd class:active={tool === 'arrow'}>A</kbd> Arrow
                <kbd class:active={tool === 'rect'}>R</kbd> Rect
                <kbd class:active={tool === 'text'}>T</kbd> Text
                <kbd class:active={tool === 'blur'}>B</kbd> Blur
                <span class="hint-sep"></span>
                <kbd>Ctrl+Z</kbd> Undo
                <span class="hint-sep"></span>
                <kbd>Enter</kbd> Ask Claude
                <kbd>S</kbd> Save
                <kbd>C</kbd> Clipboard
                <kbd>D</kbd> Diff
                <kbd>Esc</kbd> Done
            {:else if confirming}
                <kbd>E</kbd> Annotate
                <span class="hint-sep"></span>
                <kbd>↔</kbd> Adjust <kbd>⇧</kbd> ×10
                <span class="hint-sep"></span>
                <kbd>Enter</kbd> Ask Claude
                <kbd>S</kbd> Save
                <kbd>C</kbd> Clipboard
                <kbd>T</kbd> Text
                <kbd>D</kbd> Diff
                <kbd>X</kbd> Watch
                <kbd>Esc</kbd> Cancel
            {:else if windowMode}
                Click a window to capture it
                <kbd>W</kbd> Back to dragging
                <kbd>Esc</kbd> Cancel
            {:else}
                Drag to select
                {#if hasLastRegion}<kbd>R</kbd> Last Region{/if}
                {#if windowRects.length}<kbd>W</kbd> Window{/if}
                <kbd>⇧</kbd> Square
                <kbd>Alt</kbd> Center
                <span class="hint-sep"></span>
                <kbd>Enter</kbd> Ask Claude
                <kbd>S</kbd> Save
                <kbd>C</kbd> Clipboard
                <kbd>T</kbd> Text
                <kbd>D</kbd> Diff
                <kbd>Esc</kbd> Cancel
            {/if}
        </div>
    {:else}
        <div class="loading-hint">Capturing screen...</div>
    {/if}
</div>

<style>
    .overlay {
        position: fixed;
        inset: 0;
        cursor: crosshair;
        z-index: 9999;
        background: #000;
    }

    .freeze-canvas {
        position: fixed;
        top: 0;
        left: 0;
        width: 100vw;
        height: 100vh;
        pointer-events: none;
    }

    .dim {
        position: fixed;
        background: rgba(0, 0, 0, 0.45);
        pointer-events: none;
        z-index: 10000;
    }

    .dim-top { top: 0; left: 0; width: 100vw; }
    .dim-bottom { left: 0; width: 100vw; }
    .dim-left { left: 0; }
    .dim-right { }
    .dim-full { inset: 0; position: fixed; width: 100vw; height: 100vh; }

    .selection {
        position: fixed;
        border: 2px solid rgba(59, 130, 246, 0.95);
        pointer-events: none;
        z-index: 10001;
        box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.2), 0 0 12px rgba(59, 130, 246, 0.3);
    }

    /* Feature 1: pulsing border in confirming state */
    .selection.confirming {
        animation: pulse-border 1.5s ease-in-out infinite;
    }

    @keyframes pulse-border {
        0%, 100% { border-color: rgba(59, 130, 246, 0.95); box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.2), 0 0 12px rgba(59, 130, 246, 0.3); }
        50% { border-color: rgba(59, 130, 246, 0.5); box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.1), 0 0 20px rgba(59, 130, 246, 0.4); }
    }

    .corner {
        position: absolute;
        width: 16px;
        height: 16px;
        border-color: #fff;
        border-style: solid;
        border-width: 0;
    }

    .corner.tl { top: -2px; left: -2px; border-top-width: 3px; border-left-width: 3px; }
    .corner.tr { top: -2px; right: -2px; border-top-width: 3px; border-right-width: 3px; }
    .corner.bl { bottom: -2px; left: -2px; border-bottom-width: 3px; border-left-width: 3px; }
    .corner.br { bottom: -2px; right: -2px; border-bottom-width: 3px; border-right-width: 3px; }

    .dimensions {
        position: fixed;
        pointer-events: none;
        z-index: 10001;
        background: rgba(0, 0, 0, 0.88);
        color: white;
        padding: 5px 12px;
        border-radius: 6px;
        font-size: 14px;
        line-height: 1.35;
        font-family: var(--font-mono, monospace);
        white-space: nowrap;
        border: 1px solid rgba(255, 255, 255, 0.18);
        display: flex;
        align-items: center;
        gap: 8px;
    }

    .full-size {
        position: fixed;
        bottom: 20px;
        left: 50%;
        transform: translateX(-50%);
        background: rgba(0, 0, 0, 0.88);
        color: rgba(255, 255, 255, 0.88);
        padding: 5px 12px;
        border-radius: 6px;
        font-size: 13px;
        line-height: 1.35;
        font-family: var(--font-mono, monospace);
        white-space: nowrap;
        border: 1px solid rgba(255, 255, 255, 0.15);
        pointer-events: none;
        z-index: 10003;
    }

    .modifier-badge {
        color: var(--accent, #3b82f6);
        font-size: 12px;
    }

    .coordinates {
        position: absolute;
        top: -28px;
        left: 0;
        background: rgba(0, 0, 0, 0.85);
        color: rgba(255, 255, 255, 0.7);
        padding: 3px 10px;
        border-radius: 4px;
        font-size: 11px;
        font-family: monospace;
        white-space: nowrap;
        border: 1px solid rgba(255, 255, 255, 0.1);
    }

    .annotation-canvas {
        position: fixed;
        pointer-events: none;
        z-index: 10002;
    }

    .crosshair-h, .crosshair-v {
        position: fixed;
        pointer-events: none;
        z-index: 10001;
    }

    .crosshair-h {
        left: 0;
        width: 100vw;
        height: 1px;
        background: rgba(59, 130, 246, 0.6);
        box-shadow: 0 0 4px rgba(59, 130, 246, 0.3);
    }

    .crosshair-v {
        top: 0;
        height: 100vh;
        width: 1px;
        background: rgba(59, 130, 246, 0.6);
        box-shadow: 0 0 4px rgba(59, 130, 246, 0.3);
    }

    .magnifier {
        position: fixed;
        pointer-events: none;
        z-index: 10002;
        border-radius: 8px;
        border: 2px solid rgba(255, 255, 255, 0.3);
        box-shadow: 0 4px 12px rgba(0, 0, 0, 0.5);
        image-rendering: pixelated;
    }

    .color-label {
        position: fixed;
        pointer-events: none;
        z-index: 10002;
        font-family: monospace;
        font-size: 11px;
        background: rgba(0, 0, 0, 0.85);
        color: white;
        padding: 3px 8px;
        border-radius: 4px;
        display: flex;
        align-items: center;
        gap: 6px;
        border: 1px solid rgba(255, 255, 255, 0.1);
    }

    .color-swatch {
        width: 12px;
        height: 12px;
        border-radius: 2px;
        border: 1px solid rgba(255, 255, 255, 0.3);
        flex-shrink: 0;
    }

    .hint {
        position: fixed;
        top: 20px;
        left: 50%;
        transform: translateX(-50%);
        background: rgba(9, 9, 11, 0.9);
        color: var(--text-secondary, #a1a1aa);
        padding: 10px 18px;
        border-radius: var(--radius, 10px);
        font-size: 13px;
        font-family: var(--font, 'Geist Sans', sans-serif);
        pointer-events: none;
        z-index: 10003;
        backdrop-filter: blur(12px);
        display: flex;
        align-items: center;
        gap: 6px;
        border: 1px solid var(--border, rgba(255, 255, 255, 0.08));
        white-space: nowrap;
    }

    .hint :global(kbd) {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        min-width: 22px;
        height: 22px;
        padding: 0 6px;
        background: var(--bg-secondary, #27272a);
        border: 1px solid var(--border-hover, rgba(255, 255, 255, 0.15));
        border-radius: 4px;
        font-family: var(--font-mono, 'Geist Mono', monospace);
        font-size: 11px;
        font-weight: 500;
        color: var(--accent, #3b82f6);
        margin-left: 10px;
        line-height: 1;
        box-shadow: 0 1px 0 rgba(0, 0, 0, 0.4);
    }

    .hint :global(kbd:first-child) {
        margin-left: 0;
    }

    /* Active annotation tool */
    .hint :global(kbd.active) {
        background: var(--accent, #3b82f6);
        color: #fff;
        border-color: var(--accent, #3b82f6);
    }

    .hint-sep {
        display: inline-block;
        width: 1px;
        height: 16px;
        background: var(--border-hover, rgba(255, 255, 255, 0.15));
        margin: 0 4px;
        flex-shrink: 0;
    }

    .loading-hint {
        position: fixed;
        top: 50%;
        left: 50%;
        transform: translate(-50%, -50%);
        color: white;
        font-size: 18px;
        z-index: 10003;
    }
    .window-highlight {
        position: fixed;
        border: 2px solid #3b82f6;
        background: rgba(59, 130, 246, 0.12);
        box-shadow:
            0 0 0 1px rgba(0, 0, 0, 0.45),
            0 0 24px rgba(59, 130, 246, 0.35);
        pointer-events: none;
        z-index: 10;
    }

    /* Sits inside the rectangle on purpose: a label below it would fall off
       the viewport for any window that reaches the bottom edge. */
    .window-title {
        position: absolute;
        top: 8px;
        left: 8px;
        max-width: calc(100% - 16px);
        padding: 4px 8px;
        border-radius: 6px;
        background: rgba(24, 24, 27, 0.92);
        color: #fafafa;
        font-size: 12px;
        line-height: 1.4;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
    }
</style>
