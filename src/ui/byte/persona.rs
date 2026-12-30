//! The guide supplies the voice and appearance. It never interprets samples,
//! chooses a different leader, or changes which measurements are available.
use super::Skin;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Persona {
    Byte,
    Vega,
    Riff,
    Skye,
    Quill,
}

impl Skin {
    pub const fn voice(self) -> Persona {
        match self {
            Self::Night => Persona::Byte,
            Self::Expanse => Persona::Vega,
            Self::Winamp => Persona::Riff,
            Self::Cascade => Persona::Skye,
            Self::Studio => Persona::Quill,
        }
    }
}

impl Persona {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Byte => "Byte",
            Self::Vega => "Vega",
            Self::Riff => "Riff",
            Self::Skye => "Skye",
            Self::Quill => "Quill",
        }
    }

    pub const fn recap(self) -> &'static str {
        match self {
            Self::Byte => "Recap",
            Self::Vega => "Briefing",
            Self::Riff => "Replay",
            Self::Skye => "Summary",
            Self::Quill => "Overview",
        }
    }

    pub const fn help(self) -> &'static str {
        match self {
            Self::Byte => {
                "Try “Which apps are growing?”, “CPU bursts”, “Who was writing?” or “Container RAM”. I use local readings only."
            }
            Self::Vega => {
                "Pick a system to inspect. Try “CPU bursts”, “GPU peak” or “network 30m”. I use local readings only."
            }
            Self::Riff => {
                "Want the highlights? Try “top apps”, “CPU bursts” or “GPU peak”. I use local readings only."
            }
            Self::Skye => {
                "From up here I can spot a spike. Try “CPU peak”, “Which apps are growing?” or “RAM 15m”. I use local readings only."
            }
            Self::Quill => {
                "Ask me for an overview, “CPU peak”, “disk reads” or “top apps”. I use the readings on this PC."
            }
        }
    }

    pub const fn unknown(self) -> &'static str {
        match self {
            Self::Byte => {
                "I only know this PC’s counters. Try CPU, GPU, RAM, traffic, disk, energy or a recap."
            }
            Self::Vega => {
                "No matching instrument. Ask me about CPU, GPU, RAM, traffic, disk or energy."
            }
            Self::Riff => {
                "I missed that one. Try “top apps” or give me a meter name, like CPU or RAM."
            }
            Self::Skye => {
                "I couldn’t match that to a reading. Would a recap help? You can also ask about CPU or memory."
            }
            Self::Quill => {
                "I couldn’t find a matching reading. Try “overview”, “top apps” or “CPU peak”."
            }
        }
    }
}

/// The authored identity supplies display strings. Only a built-in voice
/// may interpret an observation or choose a reply.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Guide {
    pub skin: Skin,
    pub name: String,
    pub role: String,
    pub hello: String,
    pub waiting: String,
    pub title: String,
}

impl Guide {
    #[cfg(test)]
    pub fn new(skin: Skin) -> Self {
        skin.guide().clone()
    }

    pub fn voice(&self) -> Persona {
        self.skin.voice()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn role(&self) -> &str {
        &self.role
    }
    pub fn hello(&self) -> &str {
        &self.hello
    }
    pub fn recap(&self) -> &'static str {
        self.voice().recap()
    }

    // A name on its own can be an app or a process. Only treat it as a
    // salutation with a greeting or an explicit separator.
    pub(super) fn addressed<'a>(&self, text: &'a str) -> &'a str {
        let text = text.trim();
        if let Some((name, rest)) = text.split_once([',', ':'])
            && name.trim().eq_ignore_ascii_case(self.name())
            && !rest.trim().is_empty()
        {
            rest.trim()
        } else {
            text
        }
    }

    pub(super) fn is_greeting(&self, text: &str) -> bool {
        let line = text
            .trim()
            .trim_end_matches(['!', '.', '?'])
            .to_ascii_lowercase();
        if matches!(
            line.as_str(),
            "hi" | "hello" | "hey" | "who are you" | "what's your name" | "what’s your name"
        ) {
            return true;
        }
        line.split_once(' ').is_some_and(|(hello, name)| {
            matches!(hello.trim_end_matches(','), "hi" | "hello" | "hey")
                && name.trim().eq_ignore_ascii_case(self.name())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn introductions_and_named_questions_use_the_current_guide() {
        let ctx = Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        for skin in Skin::ALL {
            let guide = skin.design().guide.clone();
            byte.set_guide(guide.clone());
            let name = guide.name();
            assert!(byte.speech.text.contains(name));
            for question in ["Who are you?".to_string(), format!("Hello, {name}!")] {
                byte.draft = question;
                byte.ask();
                assert!(byte.talk == Conversation::Greeting);
                assert_eq!(byte.speech.text, guide.hello());
            }
            byte.draft = format!("{name}, CPU peak");
            byte.ask();
            assert!(byte.talk == Conversation::Question(Ask::Resource(Topic::Cpu)));
            assert!(byte.draft.is_empty());
            assert_eq!(guide.addressed(name), name);
            byte.draft = format!("{name}, {}", guide.recap());
            byte.ask();
            assert!(byte.talk == Conversation::Question(Ask::Recap));
            assert_eq!(
                swarm::Question::parse(guide.recap()),
                swarm::Question::Recap
            );
        }
    }

    #[test]
    fn a_theme_change_keeps_the_draft_topic_and_window() {
        let ctx = Context::default();
        let mut byte = Byte::new(&ctx, true, 1800);
        byte.draft = "help".into();
        byte.ask();
        byte.draft = "CPU for worker.exe".into();
        for skin in Skin::ALL {
            let guide = skin.design().guide.clone();
            byte.set_guide(guide.clone());
            assert!(byte.talk == Conversation::Question(Ask::Help));
            assert_eq!(byte.speech.text, guide.voice().help());
            assert_eq!(byte.window, 1800);
            assert_eq!(byte.draft, "CPU for worker.exe");
        }
    }
}
