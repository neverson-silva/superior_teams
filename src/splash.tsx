import ReactDOM from "react-dom/client";
import { ChatStartupSplash } from "./features/chat/ChatStartupSplash";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <ChatStartupSplash />,
);
