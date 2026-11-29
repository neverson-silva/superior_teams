import { useLocale } from "../../i18n/LocaleProvider";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import { ChevronLeftRegular, ChevronRightRegular, DismissRegular } from "@fluentui/react-icons";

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
  const { t } = useLocale();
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
      className={`fixed inset-0 z-[10000] grid place-items-center overflow-hidden bg-overlay-image p-16 backdrop-blur-[10px] backdrop-saturate-[.88] transition-opacity duration-[190ms] [transition-timing-function:cubic-bezier(.2,.7,.2,1)] motion-reduce:transition-none max-[640px]:px-[52px] max-[640px]:py-[58px] ${motion === "open" ? "opacity-100" : "opacity-0"}`}
      data-state={motion}
      role="dialog"
      aria-modal="true"
      aria-label={t("message-image-viewer.view", { arg1: current.alt })}
      onClick={(event) => { if (event.target === event.currentTarget) close(); }}
      onWheel={(event) => event.preventDefault()}
      onTouchMove={(event) => event.preventDefault()}
    >
      <button
        ref={closeButtonRef}
        className="absolute right-[22px] top-[22px] z-10 grid size-[42px] cursor-pointer place-items-center rounded-full border border-white/[0.16] bg-[#242428]/95 text-app-text shadow-[0_4px_18px_rgb(0_0_0_/_0.26)] transition-[background-color,border-color,transform] duration-[140ms] hover:border-white/[0.28] hover:bg-[#3a3a40] active:scale-[.96] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright max-[640px]:right-3 max-[640px]:top-3"
        type="button"
        aria-label={t("message-image-viewer.close")}
        title={t("message-image-viewer.close")}
        onClick={close}
      >
        <DismissRegular fontSize={20} />
      </button>

      {canNavigate && <button
        className="absolute left-[22px] top-1/2 z-10 grid size-[46px] -translate-y-1/2 cursor-pointer place-items-center rounded-full border border-white/[0.16] bg-[#242428]/95 text-app-text shadow-[0_4px_18px_rgb(0_0_0_/_0.26)] transition-[background-color,border-color,transform] duration-[140ms] hover:scale-[1.04] hover:border-white/[0.28] hover:bg-[#3a3a40] active:scale-[.96] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright max-[640px]:left-2 max-[640px]:size-[38px]"
        type="button"
        aria-label={t("message-image-viewer.previous")}
        title={t("message-image-viewer.previous")}
        onClick={() => navigate(-1)}
      >
        <ChevronLeftRegular fontSize={24} />
      </button>}

      <figure className="m-0 grid max-h-full max-w-full place-items-center pointer-events-none" onMouseDown={(event) => event.stopPropagation()}>
        {imageFailed
          ? <div className="grid min-h-40 min-w-[260px] place-items-center rounded-lg border border-line bg-[#202024] text-muted" role="status">{t("message-image-viewer.loadFailed")}</div>
          : <img
              key={current.id}
              className={`block max-h-[calc(100dvh-128px)] max-w-[calc(100vw-128px)] select-none rounded-lg border border-white/[0.12] object-contain shadow-[0_20px_72px_rgb(0_0_0_/_0.44)] pointer-events-auto [transform:var(--image-viewer-origin-transform)] [transform-origin:center] transition-[transform_230ms_cubic-bezier(.2,.72,.22,1),opacity_160ms_ease] ${motion === "open" ? "[transform:translate3d(0,0,0)_scale(1)]" : motion === "closing" ? "[transform:var(--image-viewer-exit-transform)]" : ""} ${motion === "open" && index !== initialIndex ? "animate-[message-image-change_150ms_ease-out_both]" : ""} max-[640px]:max-h-[calc(100dvh-116px)] max-[640px]:max-w-[calc(100vw-104px)]`}
              style={imageStyle}
              src={current.src}
              alt={current.alt || t("message-image-viewer.enlarged")}
              draggable={false}
              onLoad={(event) => setLoadedSize({ id: current.id, width: event.currentTarget.naturalWidth, height: event.currentTarget.naturalHeight })}
              onError={() => setImageFailed(true)}
            />}
      </figure>

      {canNavigate && <>
        <button
          className="absolute right-[22px] top-1/2 z-10 grid size-[46px] -translate-y-1/2 cursor-pointer place-items-center rounded-full border border-white/[0.16] bg-[#242428]/95 text-app-text shadow-[0_4px_18px_rgb(0_0_0_/_0.26)] transition-[background-color,border-color,transform] duration-[140ms] hover:scale-[1.04] hover:border-white/[0.28] hover:bg-[#3a3a40] active:scale-[.96] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand-bright max-[640px]:right-2 max-[640px]:size-[38px]"
          type="button"
          aria-label={t("message-image-viewer.next")}
          title={t("message-image-viewer.next")}
          onClick={() => navigate(1)}
        >
          <ChevronRightRegular fontSize={24} />
        </button>
        <div className="absolute bottom-[22px] left-1/2 -translate-x-1/2 rounded-full border border-white/[0.13] bg-[#242428]/95 px-3 py-1.5 text-xs leading-[18px] text-app-text max-[640px]:bottom-3" aria-live="polite">{t("message-image-viewer.counter", { arg1: index + 1, arg2: total })}</div>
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
