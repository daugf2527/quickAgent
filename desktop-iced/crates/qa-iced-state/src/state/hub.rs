use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
pub struct HubDevice {
    pub server: String,
    pub name: String,
    pub id: String,
    pub token: String,
}

#[derive(Clone, Deserialize)]
pub struct HubRoom {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub online: bool,
    pub members: usize,
    #[serde(default)]
    pub host: bool,
    pub project: Option<String>,
    #[serde(default)]
    pub agents: Vec<HubAgent>,
    #[serde(default)]
    pub voice: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct HubAgent {
    pub id: String,
    pub owner: String,
    pub account: String,
    pub name: String,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct HubMeeting {
    pub room_id: String,
    pub code: String,
    pub host: String,
    pub project: Option<String>,
    pub expires_at: i64,
}

#[derive(Clone, Deserialize)]
pub struct HubMail {
    pub seq: i64,
    pub from: String,
    pub room_id: String,
    pub sender: String,
    pub created_at: i64,
    pub kind: String,
    pub text: String,
    pub agent_id: Option<String>,
    pub agent_owner: Option<String>,
    pub agent_name: Option<String>,
}
impl HubMail {
    pub fn may_stage(&self, me: &str, room: &HubRoom) -> bool {
        self.room_id == room.id
            && match self.kind.as_str() {
                "task" => self.from != me,
                "mention" => {
                    self.agent_owner.as_deref() == Some(me)
                        && room.agents.iter().any(|a| {
                            a.owner == me && self.agent_id.as_deref() == Some(a.id.as_str())
                        })
                }
                _ => false,
            }
    }
}
#[derive(Clone, Deserialize)]
pub struct HubPage {
    pub rooms: Vec<HubRoom>,
    pub invitations: Vec<HubMeeting>,
    pub active: Option<HubMeeting>,
    pub messages: Vec<HubMail>,
    pub cursor: i64,
    pub more: bool,
}

#[derive(Clone)]
pub enum HubReply {
    Session(HubDevice),
    Expired,
    Synced(HubPage),
    Created(HubMeeting),
    Preview(HubMeeting),
    Joined(String),
    Done,
    Sent,
}

#[derive(Clone)]
pub enum HubAction {
    Open,
    Close,
    Server(String),
    Name(String),
    Password(String),
    Login,
    Register,
    Upgrade,
    Logout,
    ConfirmLogout,
    CancelLogout,
    Create,
    Copy(bool),
    Stop(String),
    Colleague(String),
    Invite(String),
    Code(String),
    Preview,
    Decide(HubMeeting, bool),
    Select(String),
    Project(String),
    SetProject,
    AgentName(String),
    SetAgent(bool),
    Mention(String),
    VoiceJoin,
    VoiceMute,
    VoiceLeave,
    VoiceEnded(u64, Result<(), String>),
    Quote,
    Draft(String, iced::widget::text_editor::Action),
    ToggleKind,
    Send(String),
    Stage(i64),
    Tick,
    Finished {
        serial: u64,
        op: &'static str,
        result: Result<HubReply, String>,
    },
}
// Message tracing must not include credentials, invitation codes or private messages.
impl std::fmt::Debug for HubAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HubAction")
    }
}
