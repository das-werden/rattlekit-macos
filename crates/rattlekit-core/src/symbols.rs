//! `\name` input for the Unicode signs that AnTT uses: `\to` for `→`, `\==` for `≡`.
//!
//! AnTT has no input method of its own (its `docs/overview.md` says so). Names follow Agda's and
//! Lean's where those agree with what the sign means here. The first name is the one that a
//! completion list shows.

/// A sign, its names without the backslash, and what it is for.
pub struct Symbol {
    pub text: &'static str,
    pub names: &'static [&'static str],
    pub about: &'static str,
}

const fn s(text: &'static str, names: &'static [&'static str], about: &'static str) -> Symbol {
    Symbol { text, names, about }
}

pub const SYMBOLS: &[Symbol] = &[
    // Contracts.
    s("→", &["to", "->", "r", "imp"], "implies; function type"),
    s("≡", &["==", "equiv", "eq"], "equals"),
    s("≢", &["==n", "nequiv", "neq"], "is not equal to"),
    s("×", &["x", "times", "and"], "and; pair type"),
    s("⊎", &["u+", "uplus", "or"], "or; sum type"),
    s("¬", &["neg", "not"], "not"),
    s("↔", &["<->", "iff"], "if and only if"),
    s("⊤", &["top", "true"], "the claim that always holds"),
    s("⊥", &["bot", "false"], "the claim that never holds"),
    s("≤", &["<=", "le"], "at most"),
    s("≥", &[">=", "ge"], "at least"),
    s("ℕ", &["nat", "bn", "N"], "natural numbers; what an unsigned integer is in a clause"),
    s("ℤ", &["int", "bz", "Z"], "integers; what a signed integer is in a clause"),
    s("λ", &["lam", "lambda", "Gl", "fun"], "function: λ x. body"),
    s("∷", &["::", "cons"], "an element before a list"),
    s("∣", &["dvd", "mid"], "divides"),
    s("∀", &["all", "forall"], "for all"),
    s("∃", &["ex", "exists"], "exists"),
    // Proofs.
    s("𝓁", &["l", "level", "scl"], "a universe level, as in {𝓁}"),
    s("ℓ", &["ell"], "a universe level"),
    s("↦", &["|->", "mapsto", "r-|"], "a case of an elim"),
    s("∙", &[".", "bub", "trans"], "joins two equalities"),
    s("◌", &["o.", "arg", "dotted"], "an operand's place in an operator's name, as in ◌+◌"),
    s("⦃", &["{{"], "opens an instance argument"),
    s("⦄", &["}}"], "closes an instance argument"),
    s("←", &["<-", "from"], "backwards, in rw; binds, in do"),
    s("⁻¹", &["-1", "inv"], "an equality read backwards"),
    s("«", &["<<", "guillemotleft"], "opens a name that is a reserved word"),
    s("»", &[">>", "guillemotright"], "closes a name that is a reserved word"),
    s("⟦", &["[["], "opens a printed clause"),
    s("⟧", &["]]"], "closes a printed clause"),
    s("≔", &[":="], ""),
    s("Σ", &["Sigma", "GS"], "a pair whose second type depends on its first part"),
    s("Π", &["Pi", "GP"], ""),
    s("𝕀", &["I", "bI"], "the interval, for paths"),
    // Separation logic and the logic's own notation.
    s("∗", &["*", "ast", "sep"], "separating conjunction"),
    s("⨾", &[";", "fcmp"], ""),
    s("⨟", &[";;"], ""),
    s("⊢", &["|-", "vdash"], ""),
    s("⊣", &["-|", "dashv"], ""),
    s("⊑", &["sq<=", "sqsubseteq"], ""),
    s("⊏", &["sq<", "sqsubset"], ""),
    s("⊔", &["lub", "sqcup"], ""),
    s("⊓", &["glb", "sqcap"], ""),
    s("⋆", &["st", "star"], ""),
    s("▸", &["t>", "later"], ""),
    s("▹", &["tw>"], ""),
    s("▷", &["rhd", "whitetriangle"], ""),
    s("◁", &["lhd"], ""),
    s("⊳", &["vartriangleright"], ""),
    s("▶", &["T>"], ""),
    s("◀", &["T<"], ""),
    s("⇛", &["==>", "Rrightarrow"], ""),
    s("⇒", &["=>", "Rightarrow"], ""),
    s("⇐", &["<==", "Leftarrow"], ""),
    s("↠", &["->>", "twoheadrightarrow"], ""),
    s("⊕", &["o+", "oplus"], ""),
    s("⊖", &["o-", "ominus"], ""),
    s("⊗", &["ox", "otimes"], ""),
    s("⊙", &["odot"], ""),
    s("⊛", &["o*", "circledast"], ""),
    s("∘", &["o", "comp"], ""),
    s("·", &["cdot"], ""),
    s("✕", &["xx", "mul"], ""),
    s("±", &["pm", "+-"], ""),
    s("÷", &["div"], ""),
    s("√", &["sqrt"], ""),
    s("½", &["1/2", "half"], ""),
    s("∈", &["in", "mem"], "is in"),
    s("∉", &["inn", "notin"], "is not in"),
    s("⊆", &["sub=", "subseteq"], ""),
    s("⊂", &["sub", "subset"], ""),
    s("∪", &["cup", "union"], ""),
    s("∩", &["cap", "inter"], ""),
    s("∅", &["empty", "0/"], ""),
    s("≺", &["prec"], ""),
    s("≼", &["prec=", "preccurlyeq"], ""),
    s("⪯", &["preceq"], ""),
    s("≈", &["~~", "approx"], ""),
    s("≋", &["~~~"], ""),
    s("∼", &["~", "sim"], ""),
    s("≃", &["~-", "simeq"], ""),
    s("≐", &[".=", "doteq"], ""),
    s("≣", &["===", "strictequiv"], ""),
    s("≠", &["=n", "ne"], ""),
    s("∥", &["||", "parallel"], ""),
    s("∧", &["wedge", "/\\"], ""),
    s("∨", &["vee", "\\/"], ""),
    s("∫", &["integral"], ""),
    s("∇", &["nabla"], ""),
    s("⋙", &[">>>"], ""),
    s("…", &["...", "ldots"], ""),
    s("𝟘", &["b0", "bb0"], ""),
    s("𝟙", &["b1", "bb1"], ""),
    s("ℚ", &["rat", "bq", "Q"], "rational numbers"),
    s("ℝ", &["real", "br", "R"], "real numbers"),
    s("𝔼", &["bbE"], ""),
    s("𝓀", &["sck"], ""),
    s("𝓐", &["scA"], ""),
    s("𝓒", &["scC"], ""),
    s("𝓔", &["scE"], ""),
    s("𝓕", &["scF"], ""),
    s("𝓡", &["scR"], ""),
    // Greek.
    s("α", &["alpha", "Ga"], ""),
    s("β", &["beta", "Gb"], ""),
    s("γ", &["gamma", "Gg"], ""),
    s("δ", &["delta", "Gd"], ""),
    s("ε", &["epsilon", "eps", "Ge"], ""),
    s("ζ", &["zeta", "Gz"], ""),
    s("η", &["eta", "Gh"], ""),
    s("θ", &["theta", "Gth"], ""),
    s("ι", &["iota", "Gi"], ""),
    s("κ", &["kappa", "Gk"], ""),
    s("μ", &["mu", "Gm"], ""),
    s("ν", &["nu", "Gn"], ""),
    s("ξ", &["xi", "Gx"], ""),
    s("π", &["pi", "Gp"], ""),
    s("ρ", &["rho", "Gr"], ""),
    s("σ", &["sigma", "Gs"], ""),
    s("τ", &["tau", "Gt"], ""),
    s("υ", &["upsilon", "Gu"], ""),
    s("φ", &["phi", "Gf"], ""),
    s("χ", &["chi", "Gc"], ""),
    s("ψ", &["psi", "Gps"], ""),
    s("ω", &["omega", "Go"], ""),
    s("ϝ", &["digamma"], ""),
    s("Γ", &["Gamma", "GG"], ""),
    s("Δ", &["Delta", "GD"], ""),
    s("Θ", &["Theta", "GTH"], ""),
    s("Λ", &["Lambda", "GL"], ""),
    s("Ξ", &["Xi", "GX"], ""),
    s("Φ", &["Phi", "GF"], ""),
    s("Ψ", &["Psi", "GPS"], ""),
    s("Ω", &["Omega", "GO"], ""),
    // Subscripts and superscripts.
    s("₀", &["_0", "0"], ""),
    s("₁", &["_1", "1"], ""),
    s("₂", &["_2", "2"], ""),
    s("₃", &["_3", "3"], ""),
    s("₄", &["_4", "4"], ""),
    s("₅", &["_5", "5"], ""),
    s("₆", &["_6", "6"], ""),
    s("₇", &["_7", "7"], ""),
    s("₈", &["_8", "8"], ""),
    s("₉", &["_9", "9"], ""),
    s("ₑ", &["_e"], ""),
    s("ᵢ", &["_i"], ""),
    s("ₗ", &["_l"], ""),
    s("ₙ", &["_n"], ""),
    s("ₚ", &["_p"], ""),
    s("⁰", &["^0"], ""),
    s("¹", &["^1"], ""),
    s("²", &["^2"], ""),
    s("³", &["^3"], ""),
    s("⁻", &["^-"], ""),
    s("⁺", &["^+"], ""),
    s("ⁿ", &["^n"], ""),
    s("ᵇ", &["^b"], ""),
    s("ᶠ", &["^f"], ""),
    s("ˢ", &["^s"], ""),
    s("ᴰ", &["^D"], ""),
];

/// The `\name` that ends at the end of `before`: where its backslash is, and the name so far.
/// A name has no spaces.
pub fn prefix_at(before: &str) -> Option<(usize, &str)> {
    let start = before.rfind(char::is_whitespace).map(|i| i + before[i..].chars().next().unwrap().len_utf8()).unwrap_or(0);
    // The first backslash of the word, so that `\\/` and `/\` can be names, unless what stands
    // between two makes no name.
    let word = &before[start..];
    let mut best = None;
    for (i, _) in word.match_indices('\\') {
        let name = &word[i + 1..];
        if name.is_empty() || SYMBOLS.iter().any(|s| s.names.iter().any(|n| n.starts_with(name))) {
            best = best.or(Some((start + i, name)));
        }
    }
    best
}

/// The sign whose whole `\name` ends at the end of `before`, and where its backslash is.
pub fn sign_at(before: &str) -> Option<(usize, &'static str)> {
    let (start, name) = prefix_at(before)?;
    let sign = SYMBOLS.iter().find(|s| s.names.contains(&name))?;
    Some((start, sign.text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_unique_and_typable() {
        let mut seen = HashSet::new();
        for s in SYMBOLS {
            assert!(!s.names.is_empty());
            for n in s.names {
                assert!(n.is_ascii() && !n.contains(' '), "{n}");
                assert!(seen.insert(*n), "two signs are named \\{n}");
            }
        }
        let texts: HashSet<_> = SYMBOLS.iter().map(|s| s.text).collect();
        assert_eq!(texts.len(), SYMBOLS.len());
    }

    /// Every sign that at least three `.antt` files of Rattle 3237c1496 have (of about 17,000), and
    /// those of its contracts.
    #[test]
    fn covers_what_rattle_uses() {
        let used = "◌λ→≡ℕ×∷𝓁⦃⦄∙≤↦←⊎¬⨾≢⊥₂₁ℤρτκ⊑∗⊢₀⁻¹πε≥σ⋆₃𝟘ℝ▸⇛𝟙βα⊕φℚℓ∈±✕γ₄⊤Γ≔ϝΦμ▹∥ᴰ₅«»∣⊆↔ωδ⊖Δ≺·⨟ν⊗χ₆⊔⊛≼⇒₇θ▷◁₈⊳½Ψ²ᵇ₉≈⊙⇐ηΘ⪯∪…▶𝔼≋∫ψ↠∘ₗΠ⊏ᶠ𝓕Ω∀⊂υι𝓡≐◀Ξ∼≣√÷ᵢ⋙ₚ";
        let missing: String = used.chars().filter(|c| !SYMBOLS.iter().any(|s| s.text.contains(*c))).collect();
        assert_eq!(missing, "");
    }

    #[test]
    fn finds_the_prefix() {
        assert_eq!(prefix_at("ensures { x \\t"), Some((12, "t")));
        assert_eq!(prefix_at("(\\"), Some((1, "")));
        assert_eq!(prefix_at("a \\to b"), None);
        assert_eq!(prefix_at("x\\<="), Some((1, "<=")));
        assert_eq!(prefix_at("ℕ \\/\\"), Some((4, "/\\")));
        assert_eq!(prefix_at("\\zzz"), None);
        assert_eq!(sign_at("n \\<="), Some((2, "≤")));
        assert_eq!(sign_at("n \\nequi"), None);
    }
}
