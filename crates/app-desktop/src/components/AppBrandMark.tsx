import teamsAppIcon from "../assets/microsoft-teams-app-icon.png";

type AppBrandMarkProps = {
  className?: string;
};

export function AppBrandMark({ className = "size-12" }: AppBrandMarkProps) {
  return <img src={teamsAppIcon} className={className} alt="" aria-hidden="true" />;
}
