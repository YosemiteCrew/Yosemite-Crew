//! The shipped questionnaires, in presentation order. Image names refer to
//! the companion app's bundled artwork. Keep the original instructions and
//! attribution with each scale.

use super::super::{OVERVIEWS, Overview, normalize};

pub(super) struct Question {
    pub id: &'static str,
    pub title: &'static str,
    pub options: &'static [(&'static str, &'static str, Option<&'static str>)],
}

pub(super) struct Scale {
    pub overview: &'static Overview,
    pub species: &'static str,
    pub paragraphs: &'static [&'static str],
    pub questions: &'static [Question],
}

const SCALES: &[Scale] = &[
    Scale {
        overview: &OVERVIEWS[0],
        species: "cat",
        paragraphs: &[
            "Pain is often difficult to recognize in cats due to their unique behavior. Veterinary health professionals do not always receive education on the subject making pain recognition a daily challenge in feline medicine.",
            "The Feline Grimace Scale (FGS) (© Université de Montréal 2019) is a valid, fast, reliable and easy-to-use tool that can help with pain assessment. Based on the scores of the Feline Grimace Scale, it is possible to know if the administration of analgesics (i.e. pain killers) is required helping veterinarians with clinical decisions in pain management.",
        ],
        questions: &[
            Question {
                id: "fgs-ear-position",
                title: "Ear Position",
                options: &[
                    (
                        "ears-forward",
                        "Ears facing forward",
                        Some("felineEarForward"),
                    ),
                    (
                        "ears-apart",
                        "Ears slightly pulled apart",
                        Some("felineEarApart"),
                    ),
                    (
                        "ears-outwards",
                        "Ears rotated outwards",
                        Some("felineEarOutwards"),
                    ),
                ],
            },
            Question {
                id: "fgs-orbital-tightening",
                title: "Orbital Tightening",
                options: &[
                    ("eyes-opened", "Eyes opened", Some("felineOrbitalOpened")),
                    (
                        "eyes-partially-closed",
                        "Eyes partially closed",
                        Some("felineOrbitalPartial"),
                    ),
                    (
                        "eyes-squinted",
                        "Squinted eyes",
                        Some("felineOrbitalSquint"),
                    ),
                ],
            },
            Question {
                id: "fgs-muzzle-tension",
                title: "Muzzle Tension",
                options: &[
                    (
                        "muzzle-relaxed",
                        "Relaxed (round shape)",
                        Some("felineMuzzleRelaxed"),
                    ),
                    ("muzzle-mild", "Mild tense muzzle", Some("felineMuzzleMild")),
                    (
                        "muzzle-tense",
                        "Tense (elliptical shape)",
                        Some("felineMuzzleTense"),
                    ),
                ],
            },
            Question {
                id: "fgs-whisker-change",
                title: "Whisker Change",
                options: &[
                    (
                        "whisker-loose",
                        "Loose (relaxed) and curved",
                        Some("felineWhiskerLoose"),
                    ),
                    (
                        "whisker-slightly-curved",
                        "Slightly curved or straight (closer together)",
                        Some("felineWhiskerStraight"),
                    ),
                    (
                        "whisker-forward",
                        "Straight and moving forward (rostrally, away from the face)",
                        Some("felineWhiskerForward"),
                    ),
                ],
            },
            Question {
                id: "fgs-head-position",
                title: "Head Position",
                options: &[
                    (
                        "head-above-shoulder",
                        "Head above the shoulder line",
                        Some("felineHeadAbove"),
                    ),
                    (
                        "head-aligned",
                        "Head aligned with the shoulder line",
                        Some("felineHeadAligned"),
                    ),
                    (
                        "head-below",
                        "Head below the shoulder line or tilted down (chin toward the chest)",
                        Some("felineHeadBelow"),
                    ),
                ],
            },
        ],
    },
    Scale {
        overview: &OVERVIEWS[1],
        species: "dog",
        paragraphs: &[
            "By using a structured approach rather than relying only on subjective observation, the Canine Acute Pain Scale improves accuracy in pain assessment, guides analgesic decisions, and ultimately enhances the animal’s comfort and recovery.",
        ],
        questions: &[
            Question {
                id: "caps-behaviour-rest",
                title: "Behaviour at Rest",
                options: &[
                    ("rest-comfortable", "Comfortable, happy, relaxed", None),
                    (
                        "rest-restless",
                        "Slightly restless, easily distracted",
                        None,
                    ),
                    (
                        "rest-uncomfortable",
                        "Looks uncomfortable, may whimper, worried facial expression",
                        None,
                    ),
                    (
                        "rest-guarding",
                        "Unsettled, crying/groaning, guarding wound, reluctant to move",
                        None,
                    ),
                    (
                        "rest-severe",
                        "Constant crying, screaming, unresponsive, difficult to distract",
                        None,
                    ),
                ],
            },
            Question {
                id: "caps-interest-surroundings",
                title: "Interest in Surroundings/People",
                options: &[
                    ("interest-curious", "Curious, eager to interact", None),
                    ("interest-distracted", "Easily distracted", None),
                    (
                        "interest-reluctant",
                        "Reluctant, not eager but will look around",
                        None,
                    ),
                    (
                        "interest-unwilling",
                        "May ignore surroundings, unwilling to move",
                        None,
                    ),
                    (
                        "interest-unresponsive",
                        "Unresponsive to surroundings",
                        None,
                    ),
                ],
            },
            Question {
                id: "caps-response-palpation",
                title: "Response to Palpation",
                options: &[
                    ("palpation-none", "No reaction", None),
                    ("palpation-look", "Looks around or flinches", None),
                    ("palpation-flinch", "Flinches/whimpers/pulls away", None),
                    (
                        "palpation-strong",
                        "Strong cry, growl, bite threat, dramatic pulling away",
                        None,
                    ),
                    (
                        "palpation-intense",
                        "Cries even at non-painful touch, may react aggressively",
                        None,
                    ),
                ],
            },
            Question {
                id: "caps-wound-interaction",
                title: "Wound/Site Interaction",
                options: &[
                    ("wound-none", "Not bothering wound or surgery site", None),
                    ("wound-occasional", "Occasionally licks or rubs site", None),
                    (
                        "wound-frequent",
                        "Frequently licks, whimpers when unattended",
                        None,
                    ),
                    (
                        "wound-chewing",
                        "Chewing/biting wound, guarding body part",
                        None,
                    ),
                    (
                        "wound-constant",
                        "Constant chewing/biting, unwilling to move",
                        None,
                    ),
                ],
            },
            Question {
                id: "caps-body-tension",
                title: "Body Tension/Movement",
                options: &[
                    ("tension-relaxed", "Relaxed, normal movement", None),
                    ("tension-mild", "Mild tension", None),
                    (
                        "tension-moderate",
                        "Mild to moderate tension, hesitant to move",
                        None,
                    ),
                    (
                        "tension-severe",
                        "Moderate to severe tension, rigid to touch",
                        None,
                    ),
                    (
                        "tension-immobile",
                        "Completely rigid, avoids any movement",
                        None,
                    ),
                ],
            },
        ],
    },
    Scale {
        overview: &OVERVIEWS[2],
        species: "horse",
        paragraphs: &[
            "It is widely used in both clinical practice and research to improve pain detection, ensure timely treatment, and enhance animal welfare.",
        ],
        questions: &[
            Question {
                id: "egs-ear-position",
                title: "Stiffly backwards ear",
                options: &[
                    (
                        "ear-not-present",
                        "Not present",
                        Some("equineEarNotPresent"),
                    ),
                    (
                        "ear-moderate",
                        "Moderately present",
                        Some("equineEarModerate"),
                    ),
                    ("ear-obvious", "Obviously present", Some("equineEarObvious")),
                ],
            },
            Question {
                id: "egs-orbital-tightening",
                title: "Orbital tightening",
                options: &[
                    (
                        "orbital-not-present",
                        "Orbital tightening not present",
                        Some("equineOrbitalNotPresent"),
                    ),
                    (
                        "orbital-moderate",
                        "Orbital tightening moderately present",
                        Some("equineOrbitalModerate"),
                    ),
                    (
                        "orbital-obvious",
                        "Orbital tightening obviously present",
                        Some("equineOrbitalObvious"),
                    ),
                ],
            },
            Question {
                id: "egs-eye-tension",
                title: "Tension above the eye area",
                options: &[
                    (
                        "eye-not-present",
                        "Not present",
                        Some("equineEyeNotPresent"),
                    ),
                    (
                        "eye-moderate",
                        "Moderately present",
                        Some("equineEyeModerate"),
                    ),
                    ("eye-obvious", "Obviously present", Some("equineEyeObvious")),
                ],
            },
            Question {
                id: "egs-chewing-muscle",
                title: "Prominently strained chewing muscles",
                options: &[
                    (
                        "chewing-not-present",
                        "Not present",
                        Some("equineChewingNotPresent"),
                    ),
                    (
                        "chewing-moderate",
                        "Moderately present",
                        Some("equineChewingModerate"),
                    ),
                    (
                        "chewing-obvious",
                        "Obviously present",
                        Some("equineChewingObvious"),
                    ),
                ],
            },
            Question {
                id: "egs-mouth-strain",
                title: "Mouth strained and pronounced chin",
                options: &[
                    (
                        "mouth-not-present",
                        "Not present",
                        Some("equineMouthNotPresent"),
                    ),
                    (
                        "mouth-moderate",
                        "Moderately present",
                        Some("equineMouthModerate"),
                    ),
                    (
                        "mouth-obvious",
                        "Obviously present",
                        Some("equineMouthObvious"),
                    ),
                ],
            },
            Question {
                id: "egs-nostril-profile",
                title: "Strained nostrils and flattening of the profile",
                options: &[
                    (
                        "nostril-not-present",
                        "Not present",
                        Some("equineNostrilNotPresent"),
                    ),
                    (
                        "nostril-moderate",
                        "Moderately present",
                        Some("equineNostrilModerate"),
                    ),
                    (
                        "nostril-obvious",
                        "Obviously present",
                        Some("equineNostrilObvious"),
                    ),
                ],
            },
        ],
    },
];

pub(super) fn species(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    [("feline", "cat"), ("canine", "dog"), ("equine", "horse")]
        .into_iter()
        .find(|(kind, animal)| lower.contains(kind) || lower.contains(animal))
        .map(|(_, animal)| animal)
}

pub(super) fn scale(id: &str, name: &str, category: &str) -> Option<&'static Scale> {
    let remote = normalize(name);
    SCALES
        .iter()
        .find(|s| s.overview.id == id)
        .or_else(|| {
            SCALES
                .iter()
                .find(|s| remote.contains(&normalize(s.overview.name)))
        })
        .or_else(|| {
            SCALES
                .iter()
                .find(|s| s.species == species(name).unwrap_or(category))
        })
}
