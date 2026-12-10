import { useEffect, useRef, useState } from "react";
import { loadTeamPhoto } from "./team-photos";

export function TeamAvatar({ teamId, teamName }: { teamId: string; teamName: string }) {
  const root = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  const [photo, setPhoto] = useState<{ teamId: string; src: string | null }>();

  useEffect(() => {
    if (visible || !root.current) return;
    if (typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry?.isIntersecting) return;
      setVisible(true);
      observer.disconnect();
    }, { rootMargin: "96px" });
    observer.observe(root.current);
    return () => observer.disconnect();
  }, [visible]);

  useEffect(() => {
    if (!visible) return;
    let active = true;
    void loadTeamPhoto(teamId).then((src) => {
      if (active) setPhoto({ teamId, src });
    });
    return () => { active = false; };
  }, [teamId, visible]);

  const src = photo?.teamId === teamId ? photo.src : null;
  return (
    <span ref={root} className="relative grid size-[26px] shrink-0 place-items-center overflow-hidden rounded-[7px] bg-brand text-[9px] font-bold text-text-on-accent max-[680px]:size-[22px] max-[680px]:text-[8px]" aria-hidden="true">
      {initialsFor(teamName)}
      {visible && src && <img className="absolute inset-0 size-full object-cover" src={src} alt="" draggable={false} decoding="async" onError={() => setPhoto({ teamId, src: null })} />}
    </span>
  );
}

function initialsFor(name: string) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length < 2) return (words[0] ?? "T").slice(0, 2).toUpperCase();
  return `${words[0][0]}${words[words.length - 1][0]}`.toUpperCase();
}
