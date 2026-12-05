use std::sync::Arc;

use super::model::FieldDeclaration;

pub(super) fn apply_patches(field: &mut FieldDeclaration, build: i32) {
    let name = field.var_name.as_ref();
    if (0..=990).contains(&build) {
        let encoder = match name {
            "angExtraLocalAngles"
            | "angLocalAngles"
            | "m_angInitialAngles"
            | "m_angRotation"
            | "m_ragAngles"
            | "m_vLightDirection" => {
                if field.parent_name.as_ref() == "CBodyComponentBaseAnimatingOverlay" {
                    Some("qangle_pitch_yaw")
                } else {
                    Some("QAngle")
                }
            }
            "dirPrimary"
            | "localSound"
            | "m_flElasticity"
            | "m_location"
            | "m_poolOrigin"
            | "m_ragPos"
            | "m_vecEndPos"
            | "m_vecLadderDir"
            | "m_vecPlayerMountPositionBottom"
            | "m_vecPlayerMountPositionTop"
            | "m_viewtarget"
            | "m_WorldMaxs"
            | "m_WorldMins"
            | "origin"
            | "vecLocalOrigin" => Some("coord"),
            "m_vecLadderNormal" => Some("normal"),
            _ => None,
        };
        if let Some(encoder) = encoder {
            field.encoder = Arc::from(encoder);
        }
    }
    if (0..=954).contains(&build) && matches!(name, "m_flMana" | "m_flMaxMana") {
        // Preserve gem's unconditional legacy range correction.
        field.float_parameters.low = None;
        field.float_parameters.high = Some(8192.0);
    }
    if (1016..=1027).contains(&build)
        && matches!(
            name,
            "m_bItemWhiteList"
                | "m_bWorldTreeState"
                | "m_iPlayerIDsInControl"
                | "m_iPlayerSteamID"
                | "m_ulTeamBannerLogo"
                | "m_ulTeamBaseLogo"
                | "m_ulTeamLogo"
        )
    {
        field.encoder = Arc::from("fixed64");
    }
    match name {
        "m_flSimulationTime" | "m_flAnimTime" => field.encoder = Arc::from("simtime"),
        "m_flRuneTime" => field.encoder = Arc::from("runetime"),
        _ => {}
    }
}
