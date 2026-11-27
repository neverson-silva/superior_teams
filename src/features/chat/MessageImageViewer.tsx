import { useEffect, useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import { ChevronLeft, ChevronRight, X } from "lucide-react";

export type MessageImageViewerItem = {
  id: string;
  src: string;
  alt: string;
  width: number | null;
  height: number | null;
  position: number;
};

export type MessageImageOrigin = {
  left: number;
  top: number;
  width: number;
  height: number;
  naturalWidth: number;
  naturalHeight: number;
};

type Props = {
  items: MessageImageViewerItem[];
  initialIndex: number;
  origin: MessageImageOrigin;
  onDismiss: () => void;
};

type MotionState = "opening" | "open" | "closing";

export function MessageImageViewer({ items, initialIndex, origin, onDismiss }: Props) {
  const [index, setIndex] = useState(() => Math.max(0, Math.min(initialIndex, items.length - 1)));
  const [motion, setMotion] = useState<MotionState>("opening");
  const [imageFailed, setImageFailed] = useState(false);
  const [loadedSize, setLoadedSize] = useState<{ id: string; width: number; height: number } | null>(null);
  const [, setViewportVersion] = useState(0);
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const motionRef = useRef<MotionState>("opening");
  const dismissTimer = useRef<number | null>(null);

  const current = items[index];
  const total = items.length;
  const canNavigate = total > 1;
  const currentWidth = Math.max(1, current?.width ?? ((loadedSize?.id === current?.id ? loadedSize.width : 0) || (index === initialIndex ? origin.naturalWidth : origin.width)));
  const currentHeight = Math.max(1, current?.height ?? ((loadedSize?.id === current?.id ? loadedSize.height : 0) || (index === initialIndex ? origin.naturalHeight : origin.height)));
  const fit = fitImage(currentWidth, currentHeight);
  const returnsToOrigin = motion === "closing" && index === initialIndex;
  const originTransform = getOriginTransform(origin, fit.width, fit.height);

  useEffect(() => {
    const previousBodyOverflow = document.body.style.overflow;
    const previousRootOverflow = document.documentElement.style.overflow;
    document.body.style.overflow = "hidden";
    document.documentElement.style.overflow = "hidden";

    let secondFrame: number | null = null;
    const firstFrame = window.requestAnimationFrame(() => {
      secondFrame = window.requestAnimationFrame(() => {
        if (motionRef.current !== "opening") return;
        motionRef.current = "open";
        setMotion("open");
        closeButtonRef.current?.focus({ preventScroll: true });
      });
    });

    return () => {
      window.cancelAnimationFrame(firstFrame);
      if (secondFrame !== null) window.cancelAnimationFrame(secondFrame);
      if (dismissTimer.current !== null) window.clearTimeout(dismissTimer.current);
      document.body.style.overflow = previousBodyOverflow;
      document.documentElement.style.overflow = previousRootOverflow;
    };
  }, []);

  useEffect(() => {
    const onResize = () => setViewportVersion((version) => version + 1);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close();
        return;
      }
      if (event.key === "ArrowLeft" && canNavigate) {
        event.preventDefault();
        navigate(-1);
        return;
      }
      if (event.key === "ArrowRight" && canNavigate) {
        event.preventDefault();
        navigate(1);
        return;
      }
      if (event.key === "Tab") trapFocus(event);
    };

    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  });

  const close = () => {
    if (motionRef.current === "closing") return;
    motionRef.current = "closing";
    setMotion("closing");
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    dismissTimer.current = window.setTimeout(onDismiss, reducedMotion ? 0 : 240);
  };

  const navigate = (delta: number) => {
    setImageFailed(false);
    setIndex((value) => (value + delta + total) % total);
  };

  const trapFocus = (event: KeyboardEvent) => {
    const controls = rootRef.current?.querySelectorAll<HTMLElement>("button:not(:disabled)");
    if (!controls?.length) return;
    const first = controls[0]!;
    const last = controls[controls.length - 1]!;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  if (!current || !document.body) return null;

  const imageStyle = {
    width: `${fit.width}px`,
    height: `${fit.height}px`,
    "--image-viewer-origin-transform": originTransform,
    "--image-viewer-exit-transform": returnsToOrigin ? originTransform : "translate3d(0, 0, 0) scale(.975)",
  } as CSSProperties;

  return createPortal(
    <div
      ref={rootRef}
      className="message-image-viewer"
      data-state={motion}
      role="dialog"
      aria-modal="true"
      aria-label={current.alt ? `Visualização da imagem: ${current.alt}` : "Visualização da imagem"}
      onClick={(event) => { if (event.target === event.currentTarget) close(); }}
      onWheel={(event) => event.preventDefault()}
      onTouchMove={(event) => event.preventDefault()}
    >
      <button
        ref={closeButtonRef}
        className="message-image-viewer__close"
        type="button"
        aria-label="Fechar visualização da imagem"
        title="Fechar"
        onClick={close}
      >
        <X size={20} strokeWidth={1.8} />
      </button>

      {canNavigate && <button
        className="message-image-viewer__navigation message-image-viewer__navigation--previous"
        type="button"
        aria-label="Imagem anterior"
        title="Imagem anterior"
        onClick={() => navigate(-1)}
      >
        <ChevronLeft size={24} strokeWidth={1.8} />
      </button>}

      <figure className="message-image-viewer__figure" onMouseDown={(event) => event.stopPropagation()}>
        {imageFailed
          ? <div className="message-image-viewer__unavailable" role="status">Não foi possível carregar esta imagem.</div>
          : <img
              key={current.id}
              className={`message-image-viewer__image${motion === "open" && index !== initialIndex ? " message-image-viewer__image--change" : ""}`}
              style={imageStyle}
              src={current.src}
              alt={current.alt || "Imagem ampliada"}
              draggable={false}
              onLoad={(event) => setLoadedSize({ id: current.id, width: event.currentTarget.naturalWidth, height: event.currentTarget.naturalHeight })}
              onError={() => setImageFailed(true)}
            />}
      </figure>

      {canNavigate && <>
        <button
          className="message-image-viewer__navigation message-image-viewer__navigation--next"
          type="button"
          aria-label="Próxima imagem"
          title="Próxima imagem"
          onClick={() => navigate(1)}
        >
          <ChevronRight size={24} strokeWidth={1.8} />
        </button>
        <div className="message-image-viewer__counter" aria-live="polite">{index + 1} de {total}</div>
      </>}
    </div>,
    document.body,
  );
}

function fitImage(width: number, height: number) {
  const compact = window.innerWidth <= 640;
  const maxWidth = Math.max(1, window.innerWidth - (compact ? 104 : 128));
  const maxHeight = Math.max(1, window.innerHeight - (compact ? 116 : 128));
  const scale = Math.min(maxWidth / width, maxHeight / height, 1);
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

function getOriginTransform(origin: MessageImageOrigin, width: number, height: number) {
  const deltaX = origin.left + origin.width / 2 - window.innerWidth / 2;
  const deltaY = origin.top + origin.height / 2 - window.innerHeight / 2;
  const scaleX = Math.max(0.01, origin.width / width);
  const scaleY = Math.max(0.01, origin.height / height);
  return `translate3d(${deltaX}px, ${deltaY}px, 0) scale(${scaleX}, ${scaleY})`;
}
