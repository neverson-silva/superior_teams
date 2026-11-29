import ReactDOM from "react-dom/client";
import { ThemeProvider } from "./components/ThemeProvider";
import { LocaleProvider } from "./i18n/LocaleProvider";
import { AuthScreen } from "./features/auth/AuthScreen";
import { hydrateLocalePreference } from "./i18n/locale";
import { bootstrapStartupDocument } from "./features/auth/startup-bootstrap";
import "./styles.css";

function startAuthWindow() {
  void hydrateLocalePreference();
  bootstrapStartupDocument();
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <LocaleProvider><ThemeProvider><AuthScreen /></ThemeProvider></LocaleProvider>,
  );
}

startAuthWindow();
