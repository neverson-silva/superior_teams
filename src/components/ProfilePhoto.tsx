import { useEffect, useRef, useState, type ReactNode } from "react";
import { loadCurrentUserPhoto, loadProfilePhoto, readCachedProfilePhoto } from "../lib/profile-photos";

export function ProfilePhoto({
  userId,
  displayName,
  fallback,
  currentUser = false,
  className = "absolute inset-0 size-full rounded-[inherit] object-cover",
  onPhotoStateChange,
}: {
  userId: string | null;
  displayName: string | null;
  fallback?: ReactNode;
  currentUser?: boolean;
  className?: string;
  onPhotoStateChange?: (state: "loading" | "ready" | "empty") => void;
}) {
  const [photo, setPhoto] = useState<{ userId: string; src: string | null } | undefined>(() => {
    if (!userId) return undefined;
    const src = readCachedProfilePhoto(userId);
    return src === undefined ? undefined : { userId, src };
  });
  const [failed, setFailed] = useState<string>();
  const [retryState, setRetryState] = useState({ userId: "", attempt: 0 });
  const onPhotoStateChangeRef = useRef(onPhotoStateChange);
  onPhotoStateChangeRef.current = onPhotoStateChange;
  const retryAttempt = retryState.userId === userId ? retryState.attempt : 0;

  useEffect(() => {
    let active = true;
    let retryTimer: number | undefined;
    if (!userId) {
      setPhoto(undefined);
      onPhotoStateChangeRef.current?.("empty");
      return () => { active = false; };
    }
    if (readCachedProfilePhoto(userId) === undefined) onPhotoStateChangeRef.current?.("loading");
    const loadPhoto = currentUser ? loadCurrentUserPhoto : loadProfilePhoto;
    const applyPhoto = (src: string | null) => {
      if (active) {
        setPhoto({ userId, src });
        onPhotoStateChangeRef.current?.(src ? "loading" : "empty");
      }
    };
    const retryCurrentUserPhoto = () => {
      if (!active || !currentUser) return;
      const delay = [1_500, 5_000, 15_000][retryAttempt];
      if (delay !== undefined) {
        retryTimer = window.setTimeout(() => setRetryState({ userId, attempt: retryAttempt + 1 }), delay);
      }
    };
    void loadPhoto(userId, applyPhoto).then(async (src) => {
      // Some tenants allow the standard `/users/{id}/photo` lookup used for
      // participant avatars while the `/me/photo` shortcut is unavailable.
      // Try that same established path for the signed-in user before showing
      // initials permanently.
      const resolved = currentUser && !src
        ? await loadProfilePhoto(userId, applyPhoto)
        : src;
      applyPhoto(resolved);
      if (!resolved) retryCurrentUserPhoto();
    }).catch(async () => {
      const fallback = currentUser ? await loadProfilePhoto(userId, applyPhoto) : null;
      if (fallback) {
        applyPhoto(fallback);
        return;
      }
      if (!active || !currentUser) return;
      setPhoto({ userId, src: null });
      onPhotoStateChangeRef.current?.("empty");
      retryCurrentUserPhoto();
    });
    return () => {
      active = false;
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
    };
  }, [currentUser, retryAttempt, userId]);

  const src = photo?.userId === userId ? photo.src : null;
  if (src && src !== failed) {
    return <img className={className} src={src} alt="" draggable={false} decoding="async" onLoad={() => onPhotoStateChangeRef.current?.("ready")} onError={() => { setFailed(src); onPhotoStateChangeRef.current?.("empty"); }} />;
  }
  if (fallback) return fallback;
  return <>{profileInitials(displayName)}</>;
}

function profileInitials(name: string | null) {
  const words = name?.trim().split(/\s+/).filter(Boolean) ?? [];
  if (words.length < 2) return (words[0] ?? "?").slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[words.length - 1][0]}`.toUpperCase();
}
