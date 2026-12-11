//! Text that carries the agent's name somewhere else: to the speech engine,
//! so it spells the wake phrase the way it is looked for, and to the agent,
//! so it knows what it is called.

use crate::wake::WakeWords;

/// The opening of the recognition prompt for engines that take one
/// (whisper.cpp does; Parakeet and Moonshine do not): it teaches the engine
/// the wake phrases. With no name it is the sentence VoxCtrl has always sent.
pub fn recognition_opening(wake: &WakeWords) -> String {
    let opening = "VoxCtrl is a voice control assistant application.";
    if wake.is_vox() {
        format!("{opening} VoxCtrl commands start with Vox Control or Hey Vox.")
    } else {
        format!(
            "{opening} VoxCtrl commands start with Hey {name} or Vox Control. {name} is the assistant.",
            name = wake.name()
        )
    }
}

/// What the agent is told about itself on every turn, ahead of the rest of
/// its instructions: the name it is called by, the one set or "Vox".
pub fn identity_instructions(wake: &WakeWords) -> String {
    format!(
        "Your name is {name}. The user calls you {name} and wakes you by saying \"Hey {name}\". When asked your name, \
         say {name}.",
        name = wake.name()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_keeps_the_sentence_vox_has_always_sent() {
        assert_eq!(
            recognition_opening(&WakeWords::default()),
            "VoxCtrl is a voice control assistant application. VoxCtrl commands start with Vox Control or Hey Vox."
        );
        assert!(identity_instructions(&WakeWords::default()).starts_with("Your name is Vox."));
    }

    #[test]
    fn a_name_is_taught_to_the_engine_and_told_to_the_agent() {
        let carl = WakeWords::named("Carl");
        assert!(recognition_opening(&carl).contains("start with Hey Carl or Vox Control"));
        assert_eq!(
            identity_instructions(&carl),
            "Your name is Carl. The user calls you Carl and wakes you by saying \"Hey Carl\". When asked your name, say Carl."
        );
    }
}
