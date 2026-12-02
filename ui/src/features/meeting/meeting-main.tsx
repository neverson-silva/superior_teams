import ReactDOM from "react-dom/client";
import { ThemeProvider } from "../../components/ThemeProvider";
import { LocaleProvider } from "../../i18n/LocaleProvider";
import { hydrateLocalePreference } from "../../i18n/locale";
import { MeetingPrejoinWindow } from "./MeetingPrejoinWindow";
import "../../styles.css";
import "./meeting-window.css";

void hydrateLocalePreference();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <LocaleProvider><ThemeProvider><MeetingPrejoinWindow /></ThemeProvider></LocaleProvider>,
);
