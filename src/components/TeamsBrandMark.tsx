type TeamsBrandMarkProps = {
  className?: string;
};

export function TeamsBrandMark({ className = "size-12" }: TeamsBrandMarkProps) {
  return (
    <svg className={className} viewBox="0 0 104 104" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true">
      <circle cx="67" cy="21" r="16" className="fill-brand-hover" />
      <circle cx="89" cy="33" r="12" className="fill-brand" />
      <path d="M43 48c0-10 8-18 18-18h12c10 0 18 8 18 18v9H43v-9Z" className="fill-brand" />
      <circle cx="31" cy="38" r="15" className="fill-brand-hover" />
      <path d="M8 84c0-13 10-23 23-23s23 10 23 23v8H8v-8Z" className="fill-brand-hover" />
      <rect x="27" y="42" width="57" height="52" rx="10" className="fill-brand" />
      <path d="M40 55h31v7h-11v23h-9V62H40v-7Z" className="fill-text-on-accent" />
    </svg>
  );
}
