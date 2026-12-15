use novadesk_domain::{
    CallDecision, DeviceCapabilities, DeviceId, DomainError, EndReason, SessionMachine,
    SessionScope, SessionState,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputCommand {
    PointerMove { x: i32, y: i32 },
    PointerButton { button: u8, pressed: bool },
    Key { code: u32, pressed: bool },
}

pub trait SignalingPort {
    fn send_call_request(
        &mut self,
        session_id: &str,
        callee: &DeviceId,
        scope: SessionScope,
    ) -> Result<(), String>;

    fn send_call_response(
        &mut self,
        session_id: &str,
        decision: CallDecision,
        granted_scope: Option<SessionScope>,
    ) -> Result<(), String>;

    fn send_session_end(&mut self, session_id: &str, reason: EndReason) -> Result<(), String>;
}

pub trait HostMediaPort {
    fn start_capture(&mut self, session_id: &str, scope: SessionScope) -> Result<(), String>;
    fn stop_capture(&mut self, session_id: &str);
    fn apply_input(&mut self, cmd: InputCommand) -> Result<(), String>;
    fn release_all_inputs(&mut self);
}

pub trait SessionEventSink {
    fn on_state_changed(&mut self, state: &SessionState);
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AppError {
    #[error(transparent)]
    Domain(#[from] DomainError),
    #[error("signaling adapter error: {0}")]
    Signaling(String),
    #[error("media adapter error: {0}")]
    Media(String),
    #[error("remote input rejected: session is not authorized for control")]
    InputNotAuthorized,
}

pub struct ClientService<S, H, E> {
    machine: SessionMachine,
    signaling: S,
    host_media: H,
    events: E,
    next_session_seq: u64,
}

impl<S, H, E> ClientService<S, H, E>
where
    S: SignalingPort,
    H: HostMediaPort,
    E: SessionEventSink,
{
    pub fn new(
        local_id: DeviceId,
        capabilities: DeviceCapabilities,
        signaling: S,
        host_media: H,
        events: E,
    ) -> Self {
        Self {
            machine: SessionMachine::new(local_id, capabilities),
            signaling,
            host_media,
            events,
            next_session_seq: 1,
        }
    }

    pub fn state(&self) -> &SessionState {
        self.machine.state()
    }

    pub fn local_id(&self) -> &DeviceId {
        self.machine.local_id()
    }

    pub fn capabilities(&self) -> &DeviceCapabilities {
        self.machine.capabilities()
    }

    pub fn host_media(&self) -> &H {
        &self.host_media
    }

    pub fn signaling(&self) -> &S {
        &self.signaling
    }

    pub fn start_call(
        &mut self,
        callee: DeviceId,
        requested_scope: SessionScope,
    ) -> Result<SessionState, AppError> {
        let session_id = format!("sess-{:04}", self.next_session_seq);
        self.machine
            .start_call(session_id.clone(), callee.clone(), requested_scope)?;
        if let Err(err) = self
            .signaling
            .send_call_request(&session_id, &callee, requested_scope)
        {
            let _ = self.machine.end(EndReason::ProtocolError);
            let _ = self.machine.reset_to_idle();
            return Err(AppError::Signaling(err));
        }
        self.next_session_seq += 1;
        let state = self.machine.state().clone();
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn receive_incoming_call(
        &mut self,
        session_id: impl Into<String>,
        caller: DeviceId,
        requested_scope: SessionScope,
    ) -> Result<SessionState, AppError> {
        let state = self
            .machine
            .receive_incoming_call(session_id, caller, requested_scope)?
            .clone();
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn accept_call(
        &mut self,
        session_id: &str,
        granted_scope: SessionScope,
    ) -> Result<SessionState, AppError> {
        self.machine.accept_incoming(session_id, granted_scope)?;
        let decision = match granted_scope {
            SessionScope::ViewOnly => CallDecision::AcceptViewOnly,
            SessionScope::Control => CallDecision::AcceptControl,
        };
        if let Err(err) =
            self.signaling
                .send_call_response(session_id, decision, Some(granted_scope))
        {
            let _ = self.machine.end(EndReason::ProtocolError);
            self.events.on_state_changed(self.machine.state());
            return Err(AppError::Signaling(err));
        }
        if let Err(err) = self.host_media.start_capture(session_id, granted_scope) {
            self.host_media.release_all_inputs();
            self.host_media.stop_capture(session_id);
            let _ = self.machine.end(EndReason::ProtocolError);
            let _ = self
                .signaling
                .send_session_end(session_id, EndReason::ProtocolError);
            self.events.on_state_changed(self.machine.state());
            return Err(AppError::Media(err));
        }
        let state = self.machine.state().clone();
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn reject_call(&mut self, session_id: &str) -> Result<SessionState, AppError> {
        let state = self.machine.reject_incoming(session_id)?.clone();
        if let Err(err) = self
            .signaling
            .send_call_response(session_id, CallDecision::Reject, None)
        {
            self.events.on_state_changed(&state);
            return Err(AppError::Signaling(err));
        }
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn receive_call_response(
        &mut self,
        session_id: &str,
        decision: CallDecision,
        granted_scope: Option<SessionScope>,
    ) -> Result<SessionState, AppError> {
        let state = self
            .machine
            .apply_call_response(session_id, decision, granted_scope)?
            .clone();
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn revoke_control(&mut self) -> Result<SessionState, AppError> {
        let state = self.machine.revoke_control()?.clone();
        self.host_media.release_all_inputs();
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn end_session(&mut self, reason: EndReason) -> Result<SessionState, AppError> {
        let session_id = active_or_pending_session_id(self.machine.state());
        let state = self.machine.end(reason)?.clone();
        self.host_media.release_all_inputs();
        if let Some(sid) = session_id {
            self.host_media.stop_capture(&sid);
            let _ = self.signaling.send_session_end(&sid, reason);
        }
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn receive_session_end(
        &mut self,
        session_id: &str,
        reason: EndReason,
    ) -> Result<SessionState, AppError> {
        let current_sid = active_or_pending_session_id(self.machine.state()).ok_or(
            DomainError::InvalidState {
                expected: "calling, incoming, or active",
            },
        )?;
        if current_sid != session_id {
            return Err(DomainError::SessionMismatch {
                expected: current_sid,
                actual: session_id.to_string(),
            }
            .into());
        }
        let state = self.machine.end(reason)?.clone();
        self.host_media.release_all_inputs();
        self.host_media.stop_capture(session_id);
        self.events.on_state_changed(&state);
        Ok(state)
    }

    pub fn handle_remote_input(&mut self, cmd: InputCommand) -> Result<(), AppError> {
        if !self.machine.is_input_authorized() {
            return Err(AppError::InputNotAuthorized);
        }
        self.host_media.apply_input(cmd).map_err(AppError::Media)
    }

    pub fn reset_to_idle(&mut self) -> Result<(), AppError> {
        self.machine.reset_to_idle()?;
        let state = self.machine.state().clone();
        self.events.on_state_changed(&state);
        Ok(())
    }
}

fn active_or_pending_session_id(state: &SessionState) -> Option<String> {
    match state {
        SessionState::Calling { session_id, .. }
        | SessionState::Incoming { session_id, .. }
        | SessionState::Active { session_id, .. } => Some(session_id.clone()),
        SessionState::Idle | SessionState::Ended { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use novadesk_domain::{PlatformKind, SessionRole};

    #[derive(Default)]
    struct MockSignaling {
        sent: Vec<String>,
    }

    impl SignalingPort for MockSignaling {
        fn send_call_request(
            &mut self,
            session_id: &str,
            callee: &DeviceId,
            scope: SessionScope,
        ) -> Result<(), String> {
            self.sent
                .push(format!("call:{session_id}:{callee}:{scope:?}"));
            Ok(())
        }

        fn send_call_response(
            &mut self,
            session_id: &str,
            decision: CallDecision,
            granted_scope: Option<SessionScope>,
        ) -> Result<(), String> {
            self.sent
                .push(format!("resp:{session_id}:{decision:?}:{granted_scope:?}"));
            Ok(())
        }

        fn send_session_end(&mut self, session_id: &str, reason: EndReason) -> Result<(), String> {
            self.sent.push(format!("end:{session_id}:{reason:?}"));
            Ok(())
        }
    }

    #[derive(Default)]
    struct MockHostMedia {
        capturing: Option<String>,
        applied_inputs: Vec<InputCommand>,
        released_count: usize,
        stopped_count: usize,
    }

    impl HostMediaPort for MockHostMedia {
        fn start_capture(&mut self, session_id: &str, _scope: SessionScope) -> Result<(), String> {
            self.capturing = Some(session_id.to_string());
            Ok(())
        }

        fn stop_capture(&mut self, _session_id: &str) {
            self.capturing = None;
            self.stopped_count += 1;
        }

        fn apply_input(&mut self, cmd: InputCommand) -> Result<(), String> {
            self.applied_inputs.push(cmd);
            Ok(())
        }

        fn release_all_inputs(&mut self) {
            self.released_count += 1;
        }
    }

    #[derive(Default)]
    struct MockEvents {
        history: Vec<SessionState>,
    }

    impl SessionEventSink for MockEvents {
        fn on_state_changed(&mut self, state: &SessionState) {
            self.history.push(state.clone());
        }
    }

    fn id(s: &str) -> DeviceId {
        DeviceId::new(s).unwrap()
    }

    fn desktop_caps() -> DeviceCapabilities {
        DeviceCapabilities {
            can_control: true,
            can_host: true,
            platform: PlatformKind::Linux,
        }
    }

    #[test]
    fn host_accept_revoke_and_end_releases_inputs_and_capture() {
        let mut svc = ClientService::new(
            id("host-01"),
            desktop_caps(),
            MockSignaling::default(),
            MockHostMedia::default(),
            MockEvents::default(),
        );

        svc.receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::Control)
            .unwrap();
        let state = svc.accept_call("sess-1", SessionScope::Control).unwrap();
        assert!(matches!(
            state,
            SessionState::Active {
                role: SessionRole::Host,
                granted_scope: SessionScope::Control,
                input_enabled: true,
                ..
            }
        ));
        assert_eq!(svc.host_media().capturing.as_deref(), Some("sess-1"));

        svc.handle_remote_input(InputCommand::PointerMove { x: 100, y: 200 })
            .unwrap();
        assert_eq!(svc.host_media().applied_inputs.len(), 1);

        // Revoke control -> inputs must be released and further inputs rejected
        svc.revoke_control().unwrap();
        assert_eq!(svc.host_media().released_count, 1);
        assert_eq!(
            svc.handle_remote_input(InputCommand::Key {
                code: 30,
                pressed: true
            })
            .unwrap_err(),
            AppError::InputNotAuthorized
        );

        // End session -> capture stopped and inputs released again
        svc.end_session(EndReason::UserEnded).unwrap();
        assert!(svc.host_media().capturing.is_none());
        assert_eq!(svc.host_media().stopped_count, 1);
        assert_eq!(svc.host_media().released_count, 2);
    }

    #[test]
    fn reject_and_duplicate_session_handling() {
        let mut svc = ClientService::new(
            id("host-01"),
            desktop_caps(),
            MockSignaling::default(),
            MockHostMedia::default(),
            MockEvents::default(),
        );

        svc.receive_incoming_call("sess-1", id("ctrl-01"), SessionScope::ViewOnly)
            .unwrap();
        // Duplicate incoming call while already handling one must fail
        assert!(svc
            .receive_incoming_call("sess-2", id("ctrl-02"), SessionScope::ViewOnly)
            .is_err());

        svc.reject_call("sess-1").unwrap();
        assert!(svc.host_media().capturing.is_none());
        assert_eq!(
            svc.signaling().sent.last().unwrap(),
            "resp:sess-1:Reject:None"
        );
    }

    #[test]
    fn controller_only_device_refuses_incoming_calls() {
        let mut svc = ClientService::new(
            id("android-01"),
            DeviceCapabilities::controller_only(PlatformKind::Android),
            MockSignaling::default(),
            MockHostMedia::default(),
            MockEvents::default(),
        );
        let err = svc
            .receive_incoming_call("sess-1", id("caller-01"), SessionScope::ViewOnly)
            .unwrap_err();
        assert_eq!(err, AppError::Domain(DomainError::HostingNotSupported));
    }

    #[test]
    fn outbound_call_and_remote_accept_then_end() {
        let mut svc = ClientService::new(
            id("ctrl-01"),
            DeviceCapabilities::controller_only(PlatformKind::Android),
            MockSignaling::default(),
            MockHostMedia::default(),
            MockEvents::default(),
        );
        let state = svc
            .start_call(id("host-01"), SessionScope::Control)
            .unwrap();
        let sid = match state {
            SessionState::Calling { session_id, .. } => session_id,
            other => panic!("unexpected state: {other:?}"),
        };
        svc.receive_call_response(
            &sid,
            CallDecision::AcceptViewOnly,
            Some(SessionScope::ViewOnly),
        )
        .unwrap();
        assert!(matches!(
            svc.state(),
            SessionState::Active {
                role: SessionRole::Controller,
                granted_scope: SessionScope::ViewOnly,
                ..
            }
        ));
        svc.receive_session_end(&sid, EndReason::Revoked).unwrap();
        svc.reset_to_idle().unwrap();
        assert_eq!(svc.state(), &SessionState::Idle);
    }
}
