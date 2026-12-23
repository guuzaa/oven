//! Keep ordinary variables editable. Only substitute complete TeX tokens.
use super::Mark;
use std::ops::Range;

fn command(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "phi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Delta" => "Δ",
        "Omega" => "Ω",
        "Sigma" => "Σ",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "pm" => "±",
        "approx" => "≈",
        "neq" | "ne" => "≠",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "in" => "∈",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "sqrt" => "√",
        "to" | "rightarrow" => "→",
        "Rightarrow" => "⇒",
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "log" => "log",
        "lim" => "lim",
        _ => return None,
    })
}

fn script(c: u8, upper: bool) -> Option<&'static str> {
    let digits = if upper {
        ["⁰", "¹", "²", "³", "⁴", "⁵", "⁶", "⁷", "⁸", "⁹"]
    } else {
        ["₀", "₁", "₂", "₃", "₄", "₅", "₆", "₇", "₈", "₉"]
    };
    Some(match (c, upper) {
        (b'0'..=b'9', _) => digits[(c - b'0') as usize],
        (b'+', true) => "⁺",
        (b'-', true) => "⁻",
        (b'n', true) => "ⁿ",
        (b'+', false) => "₊",
        (b'-', false) => "₋",
        (b'n', false) => "ₙ",
        (b'i', false) => "ᵢ",
        (b'i', true) => "ⁱ",
        _ => return None,
    })
}

fn group(input: &str) -> Option<&str> {
    let rest = input.strip_prefix('{')?;
    let end = rest.find(['{', '}'])?;
    (rest.as_bytes()[end] == b'}').then_some(&rest[..end])
}

pub(super) fn symbols(source: &str, base: usize, marks: &mut Vec<(Range<usize>, Mark)>) {
    let mut at = 0;
    let glyph = |from, to, text| (base + from..base + to, Mark::Symbol(text));
    while at < source.len() {
        let start = at;
        let c = source.as_bytes()[at];
        at += 1;
        match c {
            b'\\' => {
                let name = source[at..]
                    .bytes()
                    .take_while(u8::is_ascii_alphabetic)
                    .count();
                at += name;
                let name = &source[start + 1..at];
                if name == "frac"
                    && let Some(num) = group(&source[at..])
                    && let Some(den) = group(&source[at + num.len() + 2..])
                {
                    let mid = at + 1 + num.len();
                    let end = mid + 2 + den.len();
                    marks.push(glyph(start, at + 1, "("));
                    symbols(num, base + at + 1, marks);
                    marks.push(glyph(mid, mid + 2, ")/("));
                    symbols(den, base + mid + 2, marks);
                    marks.push(glyph(end, end + 1, ")"));
                    at = end + 1;
                } else if name == "sqrt"
                    && let Some(body) = group(&source[at..])
                {
                    let end = at + 1 + body.len();
                    marks.push(glyph(start, at + 1, "√("));
                    symbols(body, base + at + 1, marks);
                    marks.push(glyph(end, end + 1, ")"));
                    at = end + 1;
                } else if let Some(symbol) = command(name) {
                    marks.push(glyph(start, at, symbol));
                }
            }
            b'^' | b'_' => {
                let upper = c == b'^';
                let grouped = source[at..].starts_with('{');
                let first = at + usize::from(grouped);
                let Some(body) = (if grouped {
                    group(&source[at..])
                } else {
                    source.get(at..at + 1)
                }) else {
                    continue;
                };
                if body.is_empty() || !body.bytes().all(|b| script(b, upper).is_some()) {
                    continue;
                }
                at = first + body.len() + usize::from(grouped);
                for (i, b) in body.bytes().enumerate() {
                    marks.push(glyph(
                        if i == 0 { start } else { first + i },
                        if i + 1 == body.len() {
                            at
                        } else {
                            first + i + 1
                        },
                        script(b, upper).unwrap(),
                    ));
                }
            }
            _ => {}
        }
    }
}
