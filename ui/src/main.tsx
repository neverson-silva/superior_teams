import ReactDOM from "react-dom/client";
import App from "./App";
import { ThemeProvider } from "./components/ThemeProvider";
import { LocaleProvider } from "./i18n/LocaleProvider";
import { hydrateLocalePreference } from "./i18n/locale";
import { bootstrapStartupDocument } from "./features/auth/startup-bootstrap";
import "./styles.css";

function startMainWindow() {
  void hydrateLocalePreference();
  bootstrapStartupDocument();
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <LocaleProvider>
      <ThemeProvider>
        <App />
      </ThemeProvider>
    </LocaleProvider>,
  );
}

startMainWindow();
