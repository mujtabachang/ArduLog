//! Plain-English names for the numeric codes in logs and MAVLink messages.
//! Tables follow the ArduPilot 4.6.2 source (AP_Logger.h, mode.h, ModeReason.h, AP_Arming.h).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Vehicle {
    Copter,
    Plane,
    Rover,
    Sub,
    Tracker,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Info,
    Good,
    Warning,
    Error,
}

impl Vehicle {
    /// From a firmware banner such as "ArduCopter V4.6.2 (1ebd4d99)".
    pub fn from_banner(s: &str) -> Vehicle {
        let s = s.to_ascii_lowercase();
        [
            ("copter", Vehicle::Copter),
            ("plane", Vehicle::Plane),
            ("rover", Vehicle::Rover),
            ("ardusub", Vehicle::Sub),
            ("tracker", Vehicle::Tracker),
        ]
        .iter()
        .find(|(k, _)| s.contains(k) && s.contains('v'))
        .map_or(Vehicle::Unknown, |x| x.1)
    }

    /// From the `type` field of a MAVLink heartbeat (MAV_TYPE).
    pub fn from_mav_type(t: u8) -> Vehicle {
        match t {
            2 | 3 | 4 | 13 | 14 | 15 | 29 | 35 => Vehicle::Copter,
            1 | 7 | 8 | 16 | 19..=25 => Vehicle::Plane,
            10 | 11 => Vehicle::Rover,
            12 => Vehicle::Sub,
            5 => Vehicle::Tracker,
            _ => Vehicle::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Vehicle::Copter => "Copter",
            Vehicle::Plane => "Plane",
            Vehicle::Rover => "Rover",
            Vehicle::Sub => "Sub",
            Vehicle::Tracker => "Antenna tracker",
            Vehicle::Unknown => "Unknown vehicle",
        }
    }
}

pub fn mav_type_name(t: u8) -> &'static str {
    match t {
        1 => "Fixed wing",
        2 => "Quadcopter",
        3 => "Coaxial helicopter",
        4 => "Helicopter",
        5 => "Antenna tracker",
        10 => "Ground rover",
        11 => "Boat",
        12 => "Submarine",
        13 => "Hexacopter",
        14 => "Octocopter",
        15 => "Tricopter",
        19..=25 => "VTOL plane",
        29 => "Dodecacopter",
        35 => "Decacopter",
        _ => "Vehicle",
    }
}

pub fn mode_name(vehicle: Vehicle, n: i64) -> String {
    let name = match vehicle {
        Vehicle::Copter => match n {
            0 => "Stabilize",
            1 => "Acro",
            2 => "Altitude Hold",
            3 => "Auto",
            4 => "Guided",
            5 => "Loiter",
            6 => "RTL",
            7 => "Circle",
            9 => "Land",
            11 => "Drift",
            13 => "Sport",
            14 => "Flip",
            15 => "Autotune",
            16 => "Position Hold",
            17 => "Brake",
            18 => "Throw",
            19 => "Avoid ADSB",
            20 => "Guided (no GPS)",
            21 => "Smart RTL",
            22 => "Flow Hold",
            23 => "Follow",
            24 => "ZigZag",
            25 => "System ID",
            26 => "Autorotate",
            27 => "Auto RTL",
            28 => "Turtle",
            _ => "",
        },
        Vehicle::Plane => match n {
            0 => "Manual",
            1 => "Circle",
            2 => "Stabilize",
            3 => "Training",
            4 => "Acro",
            5 => "FBWA",
            6 => "FBWB",
            7 => "Cruise",
            8 => "Autotune",
            10 => "Auto",
            11 => "RTL",
            12 => "Loiter",
            13 => "Takeoff",
            14 => "Avoid ADSB",
            15 => "Guided",
            16 => "Initialising",
            17 => "QStabilize",
            18 => "QHover",
            19 => "QLoiter",
            20 => "QLand",
            21 => "QRTL",
            22 => "QAutotune",
            23 => "QAcro",
            24 => "Thermal",
            25 => "Loiter to QLand",
            26 => "Autoland",
            _ => "",
        },
        Vehicle::Rover => match n {
            0 => "Manual",
            1 => "Acro",
            3 => "Steering",
            4 => "Hold",
            5 => "Loiter",
            6 => "Follow",
            7 => "Simple",
            8 => "Dock",
            9 => "Circle",
            10 => "Auto",
            11 => "RTL",
            12 => "Smart RTL",
            15 => "Guided",
            16 => "Initialising",
            _ => "",
        },
        _ => "",
    };
    if name.is_empty() { format!("Mode {n}") } else { name.to_string() }
}

pub fn mode_reason(n: i64) -> Option<&'static str> {
    Some(match n {
        1 => "pilot (RC switch)",
        2 => "ground station",
        3 => "radio failsafe",
        4 => "battery failsafe",
        5 => "ground station failsafe",
        6 => "EKF failsafe",
        7 => "GPS glitch",
        8 => "mission ended",
        9 => "pilot throttle during landing",
        10 => "fence breached",
        11 => "terrain failsafe",
        12 => "brake timeout",
        13 => "flip complete",
        14 => "avoidance",
        15 => "avoidance recovery",
        16 => "throw complete",
        17 => "termination",
        18 => "toy mode",
        19 => "crash failsafe",
        20 => "soaring with motor running",
        21 => "thermal detected",
        22 => "thermal weakened",
        23 => "VTOL transition failed",
        24 => "VTOL takeoff failed",
        25 => "failsafe",
        26 => "initialised",
        27 => "surfacing complete",
        28 => "bad depth",
        29 => "leak failsafe",
        30 => "servo test",
        31 => "startup",
        32 => "script",
        33 => "mode unavailable",
        34 => "autorotation start",
        35 => "autorotation bailout",
        36 => "soaring altitude too high",
        37 => "soaring altitude too low",
        38 => "soaring drift exceeded",
        39 => "RTL complete, VTOL landing",
        40 => "RTL complete, autoland",
        41 => "mission command",
        42 => "FrSky command",
        43 => "fence: back to previous mode",
        44 => "QRTL instead of RTL",
        45 => "Auto RTL exit",
        46 => "loiter altitude reached, QLand",
        47 => "VTOL loiter",
        48 => "radio failsafe recovered",
        49 => "QLand instead of RTL",
        50 => "dead-reckoning failsafe",
        51 => "takeoff failsafe",
        52 => "DDS command",
        53 => "auxiliary switch",
        55 => "fence re-enabled",
        _ => return None,
    })
}

pub fn arm_method(n: i64) -> Option<&'static str> {
    Some(match n {
        0 => "rudder stick",
        1 => "ground station",
        2 => "RC switch",
        3 => "motor test",
        4 => "script",
        5 => "termination",
        6 => "CPU failsafe",
        7 => "battery failsafe",
        8 => "pause button when landed",
        9 => "advanced failsafe",
        10 => "ADSB collision action",
        11 => "parachute release",
        12 => "crash detected",
        13 => "landed",
        14 => "mission ended",
        15 => "fence breach",
        16 => "radio failsafe",
        17 => "automatic disarm delay",
        18 => "ground station failsafe",
        19 | 21 => "terrain failsafe",
        20 => "failsafe termination",
        22 => "motor detection done",
        23 => "bad flow of control",
        24 => "EKF failsafe",
        25 | 26 => "ground station failsafe",
        27 => "takeoff timeout",
        28 => "auto-landed",
        29 => "pilot input failsafe",
        30 | 31 => "toy mode landing",
        32 => "landing",
        33 => "dead-reckoning failsafe",
        34 => "blackbox",
        35 => "DDS",
        _ => return None,
    })
}

pub fn event_name(id: i64) -> Option<(&'static str, Severity)> {
    use Severity::*;
    Some(match id {
        10 => ("Armed", Info),
        11 => ("Disarmed", Info),
        15 => ("Auto armed (throttle raised, ready for autopilot control)", Info),
        17 => ("Landing maybe complete", Info),
        18 => ("Landing complete", Good),
        19 => ("GPS lost", Error),
        21 => ("Flip started", Info),
        22 => ("Flip ended", Info),
        25 => ("Home position set", Info),
        26 => ("Simple mode on", Info),
        27 => ("Simple mode off", Info),
        28 => ("Took off (no longer landed)", Info),
        29 => ("Super Simple mode on", Info),
        30 => ("Autotune started", Info),
        31 => ("Autotune off", Info),
        32 => ("Autotune restarted", Info),
        33 => ("Autotune succeeded", Good),
        34 => ("Autotune failed", Warning),
        35 => ("Autotune reached a limit", Warning),
        36 => ("Autotune: pilot testing gains", Info),
        37 => ("Autotune gains saved", Good),
        38 => ("Trim saved", Info),
        39 => ("Waypoint added", Info),
        41 => ("Fence enabled", Info),
        42 => ("Fence disabled", Info),
        43 => ("Acro trainer off", Info),
        44 => ("Acro trainer: leveling", Info),
        45 => ("Acro trainer: leveling and limited", Info),
        46 => ("Gripper grab", Info),
        47 => ("Gripper release", Info),
        49 => ("Parachute disabled", Info),
        50 => ("Parachute enabled", Info),
        51 => ("Parachute released", Warning),
        52 => ("Landing gear deployed", Info),
        53 => ("Landing gear retracted", Info),
        54 => ("Motors emergency stopped", Error),
        55 => ("Motor emergency stop cleared", Info),
        56 => ("Motor interlock disabled (motors cannot spin)", Info),
        57 => ("Motor interlock enabled (motors can spin)", Info),
        58 => ("Rotor run-up complete", Info),
        59 => ("Rotor speed below critical", Warning),
        60 => ("EKF altitude reset", Info),
        61 => ("Landing cancelled by pilot", Info),
        62 => ("EKF yaw reset", Info),
        63 => ("ADSB avoidance enabled", Info),
        64 => ("ADSB avoidance disabled", Info),
        65 => ("Proximity avoidance enabled", Info),
        66 => ("Proximity avoidance disabled", Info),
        67 => ("Primary GPS changed", Info),
        71 => ("ZigZag point A stored", Info),
        72 => ("ZigZag point B stored", Info),
        73 => ("Pilot repositioning during landing", Info),
        74 => ("Standby enabled", Info),
        75 => ("Standby disabled", Info),
        76 => ("Maximum-altitude fence enabled", Info),
        77 => ("Maximum-altitude fence disabled", Info),
        78 => ("Circle fence enabled", Info),
        79 => ("Circle fence disabled", Info),
        80 => ("Minimum-altitude fence enabled", Info),
        81 => ("Minimum-altitude fence disabled", Info),
        82 => ("Polygon fence enabled", Info),
        83 => ("Polygon fence disabled", Info),
        85 => ("EKF sources: primary set", Info),
        86 => ("EKF sources: secondary set", Info),
        87 => ("EKF sources: tertiary set", Info),
        90 => ("Primary airspeed sensor changed", Info),
        163 => ("Surfaced", Info),
        164 => ("No longer at surface", Info),
        165 => ("Reached bottom", Info),
        166 => ("Left bottom", Info),
        _ => return None,
    })
}

pub fn error_subsystem(n: i64) -> Option<&'static str> {
    Some(match n {
        1 => "Main",
        2 => "Radio",
        3 => "Compass",
        4 => "Optical flow",
        5 => "Radio failsafe",
        6 => "Battery failsafe",
        7 => "GPS failsafe",
        8 => "Ground station failsafe",
        9 => "Fence failsafe",
        10 => "Flight mode",
        11 => "GPS",
        12 => "Crash check",
        13 => "Flip",
        14 => "Autotune",
        15 => "Parachute",
        16 => "EKF check",
        17 => "EKF failsafe",
        18 => "Barometer",
        19 => "CPU load watchdog",
        20 => "ADSB failsafe",
        21 => "Terrain",
        22 => "Navigation",
        23 => "Terrain failsafe",
        24 => "EKF primary",
        25 => "Thrust loss check",
        26 => "Sensor failsafe",
        27 => "Leak failsafe",
        28 => "Pilot input",
        29 => "Vibration failsafe",
        30 => "Internal error",
        31 => "Dead-reckoning failsafe",
        _ => return None,
    })
}

/// Decodes an ERR record, e.g. (5, 1) -> "Radio failsafe: triggered".
pub fn error_text(vehicle: Vehicle, subsystem: i64, code: i64) -> (String, Severity) {
    let name = error_subsystem(subsystem).map_or(format!("Subsystem {subsystem}"), str::to_string);
    let detail: String = match (subsystem, code) {
        (10, m) => return (format!("Could not enter {} mode", mode_name(vehicle, m)), Severity::Warning),
        (24, lane) => return (format!("EKF switched to core {lane}"), Severity::Warning),
        (9, 0) => "breach cleared".into(),
        (9, bits) => {
            let kinds: Vec<&str> = [(1, "maximum altitude"), (2, "circle"), (4, "polygon"), (8, "minimum altitude")]
                .iter()
                .filter(|k| bits & k.0 != 0)
                .map(|k| k.1)
                .collect();
            format!("{} fence breached", kinds.join(" and "))
        }
        (16, 2) => "bad variance (position estimate unreliable)".into(),
        (16, 0) => "variance back to normal".into(),
        (2, 2) => "no signal from the receiver (late frame)".into(),
        (11, 2) => "glitch".into(),
        (11, 0) => "glitch cleared".into(),
        (12, 1) => "crash into ground detected, motors stopped".into(),
        (12, 2) => "loss of control detected".into(),
        (13, 2) => "flip abandoned".into(),
        (15, 2) => "not released, too low".into(),
        (15, 3) => "not released, vehicle landed".into(),
        (18, 2) => "glitch".into(),
        (18, 3) => "bad depth".into(),
        (21, 2) => "missing terrain data".into(),
        (22, 2) => "could not set destination".into(),
        (22, 3) => "RTL restarted".into(),
        (22, 4) => "circle mode could not start".into(),
        (22, 5) => "destination outside fence".into(),
        (22, 6) => "RTL without rangefinder".into(),
        (25, 1) => "possible motor or propeller failure".into(),
        (30, 1) => "internal errors detected".into(),
        (1, 1) => "sensor (INS) delay".into(),
        (5..=8 | 17 | 19 | 20 | 23 | 26 | 27 | 29 | 31, 1) => "triggered".into(),
        (5..=8 | 17 | 19 | 20 | 23 | 26 | 27 | 29 | 31, 0) => "cleared".into(),
        (_, 0) => "resolved".into(),
        (_, 1) => "failed to initialise".into(),
        (_, 4) => "unhealthy".into(),
        (_, c) => format!("code {c}"),
    };
    (format!("{name}: {detail}"), if code == 0 { Severity::Good } else { Severity::Error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_differ_between_vehicles() {
        assert_eq!(mode_name(Vehicle::Copter, 5), "Loiter");
        assert_eq!(mode_name(Vehicle::Plane, 5), "FBWA");
        assert_eq!(mode_name(Vehicle::Copter, 99), "Mode 99");
    }

    #[test]
    fn errors_read_as_english() {
        let e = |s, c| error_text(Vehicle::Copter, s, c);
        assert_eq!(e(5, 1), ("Radio failsafe: triggered".into(), Severity::Error));
        assert_eq!(e(5, 0), ("Radio failsafe: cleared".into(), Severity::Good));
        assert_eq!(e(10, 5).0, "Could not enter Loiter mode");
        assert_eq!(e(9, 3).0, "Fence failsafe: maximum altitude and circle fence breached");
        assert_eq!(e(200, 7).0, "Subsystem 200: code 7");
    }

    #[test]
    fn vehicle_from_banner() {
        assert_eq!(Vehicle::from_banner("ArduCopter V4.6.2 (1ebd4d99)"), Vehicle::Copter);
        assert_eq!(Vehicle::from_banner("ArduPlane V4.5.7"), Vehicle::Plane);
        assert_eq!(Vehicle::from_banner("New mission"), Vehicle::Unknown);
    }
}
