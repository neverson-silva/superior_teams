import ReactDOM from "react-dom/client";
import App from "./App";
import { ThemeProvider } from "./components/ThemeProvider";
import { bootstrapStartupDocument } from "./features/auth/startup-bootstrap";
import "./styles.css";

bootstrapStartupDocument();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ThemeProvider>
    <App />
  </ThemeProvider>,
);
