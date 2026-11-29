import ReactDOM from "react-dom/client";
import { ThemeProvider } from "./components/ThemeProvider";
import { ChatStartupSplash } from "./features/chat/ChatStartupSplash";
import { bootstrapStartupDocument } from "./features/auth/startup-bootstrap";
import { LocaleProvider } from "./i18n/LocaleProvider";
import { hydrateLocalePreference } from "./i18n/locale";
import "./styles.css";

function startSplashWindow() {
  void hydrateLocalePreference();
  bootstrapStartupDocument();
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <LocaleProvider><ThemeProvider><ChatStartupSplash /></ThemeProvider></LocaleProvider>,
  );
}

startSplashWindow();
