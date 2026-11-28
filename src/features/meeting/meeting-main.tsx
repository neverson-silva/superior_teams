import ReactDOM from "react-dom/client";
import { ThemeProvider } from "../../components/ThemeProvider";
import { MeetingPrejoinWindow } from "./MeetingPrejoinWindow";
import "../../styles.css";
import "./meeting-window.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ThemeProvider><MeetingPrejoinWindow /></ThemeProvider>,
);
