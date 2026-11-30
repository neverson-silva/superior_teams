import { useEffect, useRef, type RefObject } from "react";

type DismissReason = "escape" | "outside";
type LayerOptions = {
  contentRef: RefObject<HTMLElement | null>;
  triggerRef: RefObject<HTMLElement | null>;
  onDismiss: (reason: DismissReason) => void;
  modal?: boolean;
  autoFocus?: boolean;
};

type Layer = LayerOptions & { id: number };

const layers: Layer[] = [];
let nextLayerId = 0;
let listenersAttached = false;

const focusableSelector = [
  "a[href]",
  "button:not(:disabled)",
  "input:not(:disabled)",
  "select:not(:disabled)",
  "textarea:not(:disabled)",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

function topLayer() {
  return layers[layers.length - 1];
}

function focusableElements(content: HTMLElement) {
  return [...content.querySelectorAll<HTMLElement>(focusableSelector)]
    .filter((element) => element.getClientRects().length > 0 && !element.hasAttribute("hidden"));
}

function containsTarget(ref: RefObject<HTMLElement | null>, target: EventTarget | null) {
  return target instanceof Node && Boolean(ref.current?.contains(target));
}

function dismissTopLayer(reason: DismissReason) {
  const layer = topLayer();
  if (!layer) return;
  layer.onDismiss(reason);
  if (reason === "escape") {
    requestAnimationFrame(() => layer.triggerRef.current?.focus({ preventScroll: true }));
  }
}

function onPointerDown(event: PointerEvent) {
  const layer = topLayer();
  if (!layer) return;
  if (containsTarget(layer.contentRef, event.target) || containsTarget(layer.triggerRef, event.target)) return;
  dismissTopLayer("outside");
}

function onFocusIn(event: FocusEvent) {
  const layer = topLayer();
  if (!layer || layer.modal || event.target === document.body) return;
  if (containsTarget(layer.contentRef, event.target) || containsTarget(layer.triggerRef, event.target)) return;
  layer.onDismiss("outside");
}

function onKeyDown(event: KeyboardEvent) {
  const layer = topLayer();
  if (!layer) return;

  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    dismissTopLayer("escape");
    return;
  }

  if (!layer.modal || event.key !== "Tab") return;
  const content = layer.contentRef.current;
  if (!content) return;
  const focusable = focusableElements(content);
  if (!focusable.length) {
    event.preventDefault();
    content.focus({ preventScroll: true });
    return;
  }
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (event.shiftKey && (document.activeElement === first || !content.contains(document.activeElement))) {
    event.preventDefault();
    last.focus({ preventScroll: true });
  } else if (!event.shiftKey && (document.activeElement === last || !content.contains(document.activeElement))) {
    event.preventDefault();
    first.focus({ preventScroll: true });
  }
}

function attachListeners() {
  if (listenersAttached) return;
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("focusin", onFocusIn, true);
  document.addEventListener("keydown", onKeyDown, true);
  listenersAttached = true;
}

function detachListeners() {
  if (!listenersAttached || layers.length) return;
  document.removeEventListener("pointerdown", onPointerDown, true);
  document.removeEventListener("focusin", onFocusIn, true);
  document.removeEventListener("keydown", onKeyDown, true);
  listenersAttached = false;
}

function registerLayer(options: LayerOptions) {
  const layer: Layer = { ...options, id: ++nextLayerId };
  layers.push(layer);
  attachListeners();
  if (options.autoFocus) {
    requestAnimationFrame(() => {
      if (topLayer()?.id !== layer.id) return;
      const content = layer.contentRef.current;
      if (!content) return;
      const initial = content.querySelector<HTMLElement>("[data-meeting-initial-focus]");
      (initial ?? focusableElements(content)[0] ?? content).focus({ preventScroll: true });
    });
  }
  return () => {
    const index = layers.findIndex((candidate) => candidate.id === layer.id);
    if (index >= 0) layers.splice(index, 1);
    detachListeners();
  };
}

export function useMeetingDismissableLayer({
  open,
  contentRef,
  triggerRef,
  onDismiss,
  modal = false,
  autoFocus = false,
}: LayerOptions & { open: boolean }) {
  const onDismissRef = useRef(onDismiss);
  onDismissRef.current = onDismiss;

  useEffect(() => {
    if (!open) return;
    return registerLayer({
      contentRef,
      triggerRef,
      modal,
      autoFocus,
      onDismiss: (reason) => onDismissRef.current(reason),
    });
  }, [autoFocus, contentRef, modal, open, triggerRef]);
}
