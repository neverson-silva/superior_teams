import ReactDOM from "react-dom/client";
import { ThemeProvider } from "./components/ThemeProvider";
import { ChatStartupSplash } from "./features/chat/ChatStartupSplash";
import { bootstrapStartupDocument } from "./features/auth/startup-bootstrap";
import "./styles.css";

bootstrapStartupDocument();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ThemeProvider><ChatStartupSplash /></ThemeProvider>,
);
