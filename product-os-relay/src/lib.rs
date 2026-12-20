#![forbid(unsafe_code)]
#![deny(missing_docs)]

//! Contracts, gateway, and tenant policy for the Product OS relay.

pub mod direct;
pub mod diagnostics;
pub mod error;
pub mod evidence;
pub mod gateway;
pub mod metrics;
pub mod policy;
pub mod protocol;
pub mod proxy;
pub mod registry;
pub mod routing;
pub mod token;
/// TURN and STUN service contracts and discovery.
pub mod turn;
pub mod vm;

pub use direct::{
    AgentRelayClientBinding, BrowserAgentPairingAssignment, BrowserAgentPairingGrant,
    BrowserAgentPairingGrantAuthority, BrowserAgentPairingGrantIssuer,
    BrowserAgentPairingGrantVerifier, BrowserControlMessageKind, BrowserEgressPolicy,
    BrowserPairStreamClass, BrowserPairingGrantValidation, DirectCandidateKind, DirectCandidateSet,
    DirectConnectivityFailure, DirectDialRole, DirectPathCandidate, DirectPathExtension,
    DirectPathExtensionOffer, DirectPathExtensionRequest, DirectPeerEndpoint, DirectPeerIdentity,
    DirectPeerIdentityRegistry, DirectSessionGrantAuthority, DirectTunnelMode,
    IngressAgentBindingRegistry, IngressAgentBindings, TurnRestCredentials, TurnStunRelayExtension,
};
pub use error::{RelayError, RelayErrorCode};
pub use vm::{
    VmAttachAction, VmAttachGrant, VmAttachGrantAuthority, VmAttachGrantIssuer,
    VmAttachGrantValidation, VmAttachGrantVerifier, VmConsoleDisplayFrame, VmConsoleFrame,
    VmConsoleFrameLimits, VmConsoleInputEvent, VmConsoleInputFrame, VmConsoleStreamState,
};

#[cfg(test)]
mod documentation_tests {
    #[test]
    fn deployment_consent_onboarding_and_incident_guidance_is_published() {
        let readme = include_str!("../README.md");
        for required_section in [
            "## Gateway deployment and operations",
            "### Consent and participant controls",
            "### Target onboarding checklist",
            "### Incident response checklist",
        ] {
            assert!(
                readme.contains(required_section),
                "relay README is missing {required_section}"
            );
        }
        assert!(readme.contains("no direct/VPN/Tor egress"));
        assert!(readme.contains("A local stop or revoke must clear"));
    }
}
