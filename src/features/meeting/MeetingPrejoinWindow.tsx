import { useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { PrejoinScreen } from "./PrejoinScreen";
import { openTeamsMeeting } from "./meeting";

const params = new URLSearchParams(window.location.search);
const meetingTitle = params.get("title")?.trim() || "Reunião instantânea";
const joinUrl = params.get("joinUrl") || "";

export function MeetingPrejoinWindow() {
  const [joining, setJoining] = useState(false);
  const [joinIssue, setJoinIssue] = useState("");

  async function continueToTeams() {
    if (!joinUrl || joining) return;
    setJoining(true);
    setJoinIssue("");
    try {
      await openTeamsMeeting(joinUrl);
      await getCurrentWindow().close().catch(() => {});
    } catch (error) {
      setJoinIssue(error instanceof Error ? error.message : "Não foi possível abrir a reunião no Teams.");
      setJoining(false);
    }
  }

  return <PrejoinScreen
    title={meetingTitle}
    onJoin={() => void continueToTeams()}
    onCancel={() => void getCurrentWindow().close()}
    joining={joining}
    joinIssue={joinIssue}
  />;
}
