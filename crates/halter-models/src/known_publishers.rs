//! The accounts on Hugging Face whose models Halter trusts to carry an honest chat template.

/// Who an account on Hugging Face belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownPublisher {
    /// It makes models. The name is what a screen calls it.
    Maker(&'static str),
    /// It turns the models of others into files for llama.cpp.
    Uploader(&'static str),
}

/// The accounts and the names of the companies and institutes behind them.
const MAKERS: [(&str, &str); 25] = [
    ("allenai", "Ai2"),
    ("arcee-ai", "Arcee AI"),
    ("baidu", "Baidu"),
    ("ByteDance-Seed", "ByteDance"),
    ("CohereLabs", "Cohere"),
    ("deepseek-ai", "DeepSeek"),
    ("google", "Google"),
    ("HuggingFaceTB", "Hugging Face"),
    ("ibm-granite", "IBM"),
    ("internlm", "InternLM"),
    ("LiquidAI", "Liquid AI"),
    ("meta-llama", "Meta"),
    ("meta-models", "Meta"),
    ("microsoft", "Microsoft"),
    ("MiniMaxAI", "MiniMax"),
    ("mistralai", "Mistral"),
    ("moonshotai", "Moonshot AI"),
    ("nvidia", "NVIDIA"),
    ("openai", "OpenAI"),
    ("Qwen", "Qwen"),
    ("stepfun-ai", "StepFun"),
    ("tencent", "Tencent"),
    ("tiiuae", "TII"),
    ("XiaomiMiMo", "Xiaomi"),
    ("zai-org", "Z.ai"),
];

/// Accounts that convert many models by hand and repair mistakes in their templates. One that
/// converts everything by a program is not here, since it passes on whatever a model holds.
const UPLOADERS: [(&str, &str); 4] = [
    ("bartowski", "bartowski"),
    ("ggml-org", "ggml.org"),
    ("lmstudio-community", "LM Studio"),
    ("unsloth", "Unsloth"),
];

impl KnownPublisher {
    /// Who uploaded the model `id`, such as `Qwen/Qwen3-8B`, or none for an account that Halter
    /// doesn't know. Hugging Face lets no two accounts differ only in capital letters.
    pub fn of(id: &str) -> Option<KnownPublisher> {
        let (account, _) = id.split_once('/')?;
        let name_in = |known: &[(&str, &'static str)]| {
            let mut found = known.iter();
            let (_, name) = found.find(|(known, _)| known.eq_ignore_ascii_case(account))?;
            Some(*name)
        };
        let uploader = || name_in(&UPLOADERS).map(KnownPublisher::Uploader);
        name_in(&MAKERS)
            .map(KnownPublisher::Maker)
            .or_else(uploader)
    }

    /// What a screen calls it.
    pub fn name(self) -> &'static str {
        let (KnownPublisher::Maker(name) | KnownPublisher::Uploader(name)) = self;
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_whole_name_of_an_account_makes_a_publisher_known() {
        let maker = Some(KnownPublisher::Maker("Qwen"));
        let uploader = Some(KnownPublisher::Uploader("Unsloth"));
        for (id, known) in [
            ("Qwen/Qwen3-8B", maker),
            ("qwen/Qwen3-8B", maker),
            ("unsloth/Qwen3-8B-GGUF", uploader),
            ("Qwen2/Qwen3-8B", None),
            ("someone/Qwen", None),
            ("someone/Qwen/Qwen3-8B", None),
            ("Qwen", None),
        ] {
            assert_eq!(KnownPublisher::of(id), known, "{id}");
        }
        assert_eq!(uploader.map(KnownPublisher::name), Some("Unsloth"));
    }
}
