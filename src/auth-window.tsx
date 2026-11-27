import ReactDOM from "react-dom/client";
import { ThemeProvider } from "./components/ThemeProvider";
import { AuthScreen } from "./features/auth/AuthScreen";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ThemeProvider><AuthScreen /></ThemeProvider>,
);
