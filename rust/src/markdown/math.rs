//! TeX math (as written between `$`s) to Typst math: the text pandoc gives for it (it converts with
//! texmath). Rules and the symbol table were taken from pandoc's observed output. A formula this
//! module cannot read is an error, so the caller can use pandoc for the document instead of
//! writing something different.

/// A formula as Typst math, and the label given with `\label{…}` (written after the formula).
pub fn tex_to_typst(tex: &str) -> Result<(String, Option<String>), String> {
    let toks = tokenize(tex)?;
    let mut p = Parser { t: &toks, i: 0, label: None };
    let items = p.list(&[])?;
    if p.i < toks.len() {
        return Err(format!("cannot read the formula {tex:?}"));
    }
    Ok((write_list(&items), p.label))
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Cmd(String),
    Open,
    Close,
    Sub,
    Sup,
    Amp,
    Newline,
    Char(char),
    Space,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' => {
                let n = *c.get(i + 1).ok_or("a lone backslash")?;
                if n.is_ascii_alphabetic() {
                    let mut j = i + 1;
                    while j < c.len() && c[j].is_ascii_alphabetic() {
                        j += 1;
                    }
                    let mut name: String = c[i + 1..j].iter().collect();
                    if c.get(j) == Some(&'*') {
                        name.push('*');
                        j += 1;
                    }
                    out.push(Tok::Cmd(name));
                    i = j;
                } else if n == '\\' {
                    out.push(Tok::Newline);
                    i += 2;
                } else {
                    out.push(Tok::Cmd(n.to_string()));
                    i += 2;
                }
            }
            '{' => {
                out.push(Tok::Open);
                i += 1;
            }
            '}' => {
                out.push(Tok::Close);
                i += 1;
            }
            '_' => {
                out.push(Tok::Sub);
                i += 1;
            }
            '^' => {
                out.push(Tok::Sup);
                i += 1;
            }
            '&' => {
                out.push(Tok::Amp);
                i += 1;
            }
            '%' => {
                // a comment to the end of the line
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            c0 if c0.is_whitespace() => {
                if !matches!(out.last(), Some(Tok::Space)) {
                    out.push(Tok::Space);
                }
                i += 1;
            }
            _ => {
                out.push(Tok::Char(ch));
                i += 1;
            }
        }
    }
    Ok(out)
}

/// One piece of a formula.
#[derive(Clone, Debug)]
enum E {
    /// Written as it is. `glue`: no space on either side (an escaped symbol: `\(` `\,`).
    Atom { text: String, glue: bool, num: bool },
    /// Several pieces from `{ … }`.
    Group(Vec<E>),
    Script { base: Box<E>, sub: Option<Box<E>>, sup: Option<Box<E>> },
    Frac(Box<E>, Box<E>),
    /// `name(arg, arg)`.
    Func(String, Vec<E>),
    /// `\left … \right`: written with no spaces inside.
    Delim(String, Vec<E>, String),
    /// Rows of cells: `cases(…)`, `mat(…)`, or bare (aligned): (kind, rows of cells).
    Table(String, Vec<Vec<Vec<E>>>),
}

fn atom(text: &str) -> E {
    E::Atom { text: text.into(), glue: false, num: false }
}

fn glued(text: &str) -> E {
    E::Atom { text: text.into(), glue: true, num: false }
}

struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
    label: Option<String>,
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "alpha", "beta" => "beta", "gamma" => "gamma", "delta" => "delta",
        "epsilon" => "epsilon.alt", "varepsilon" => "epsilon", "zeta" => "zeta", "eta" => "eta",
        "theta" => "theta", "vartheta" => "theta.alt", "iota" => "iota", "kappa" => "kappa",
        "lambda" => "lambda", "mu" => "mu", "nu" => "nu", "xi" => "xi", "pi" => "pi",
        "varpi" => "pi.alt", "rho" => "rho", "varrho" => "𝜚", "sigma" => "sigma", "varsigma" => "𝜍",
        "tau" => "tau", "upsilon" => "upsilon", "phi" => "phi.alt", "varphi" => "phi", "chi" => "chi",
        "psi" => "psi", "omega" => "omega", "Gamma" => "Gamma", "Delta" => "Delta", "Theta" => "Theta",
        "Lambda" => "Lambda", "Xi" => "Xi", "Pi" => "Pi", "Sigma" => "Sigma", "Upsilon" => "Upsilon",
        "Phi" => "Phi", "Psi" => "Psi", "Omega" => "Omega",
        "leq" | "le" => "lt.eq", "geq" | "ge" => "gt.eq", "neq" | "ne" => "eq.not", "approx" => "approx",
        "sim" => "tilde.op", "simeq" => "tilde.eq", "cong" => "tilde.equiv", "equiv" => "equiv",
        "propto" => "prop", "prec" => "prec", "succ" => "succ", "preceq" => "prec.curly.eq",
        "succeq" => "succ.curly.eq", "ll" => "lt.double", "gg" => "gt.double", "subset" => "subset",
        "supset" => "supset", "subseteq" => "subset.eq", "supseteq" => "supset.eq", "in" => "in",
        "notin" => "in.not", "ni" => "in.rev", "mid" => "divides", "parallel" => "parallel",
        "perp" => "perp", "vdash" => "tack.r", "models" => "tack.rr", "doteq" => "eq.dot",
        "asymp" => "asymp",
        "to" | "rightarrow" | "longrightarrow" => "arrow.r", "leftarrow" | "longleftarrow" | "gets" => "arrow.l",
        "Rightarrow" | "Longrightarrow" => "arrow.r.double", "Leftarrow" => "arrow.l.double",
        "leftrightarrow" => "arrow.l.r", "Leftrightarrow" | "iff" => "arrow.l.r.double",
        "mapsto" => "mapsto", "uparrow" => "arrow.t", "downarrow" => "arrow.b",
        "implies" => "arrow.r.double.long",
        "pm" => "plus.minus", "mp" => "minus.plus", "times" => "times", "div" => "div",
        "cdot" => "dot.op", "ast" => "*", "star" => "star.op", "circ" => "compose", "bullet" => "bullet",
        "oplus" => "xor", "ominus" => "minus.o", "otimes" => "times.o", "odot" => "dot.o",
        "cup" => "union", "cap" => "inter", "wedge" | "land" => "and", "vee" | "lor" => "or",
        "infty" => "oo", "partial" => "partial", "nabla" => "nabla", "forall" => "forall",
        "exists" => "exists", "nexists" => "exists.not", "emptyset" => "nothing",
        "varnothing" => "diameter", "neg" | "lnot" => "not", "top" => "top", "bot" => "tack.t",
        "angle" => "angle", "triangle" => "triangle.stroked.t", "ell" => "ell", "hbar" => "ℏ",
        "Re" => "Re", "Im" => "Im", "aleph" => "ℵ", "prime" => "'", "dagger" => "dagger",
        "ldots" | "dots" => "dots.h", "cdots" => "dots.h.c", "vdots" => "dots.v", "ddots" => "dots.down",
        "langle" => "chevron.l", "rangle" => "chevron.r", "lfloor" => "floor.l", "rfloor" => "floor.r",
        "lceil" => "ceil.l", "rceil" => "ceil.r", "Vert" => "bar.v.double", "backslash" => "without",
        "cdotp" => "dot.c", "colon" => ":",
        "sum" => "sum", "prod" => "product", "coprod" => "product.co", "int" => "integral",
        "iint" => "integral.double", "iiint" => "integral.triple", "oint" => "integral.cont",
        "bigcup" => "union.big", "bigcap" => "inter.big", "bigoplus" => "xor.big",
        "bigotimes" => "times.o.big", "bigvee" => "or.big", "bigwedge" => "and.big",
        "log" => "log", "ln" => "ln", "exp" => "exp", "sin" => "sin", "cos" => "cos", "tan" => "tan",
        "sec" => "sec", "csc" => "csc", "cot" => "cot", "arcsin" => "arcsin", "arccos" => "arccos",
        "arctan" => "arctan", "sinh" => "sinh", "cosh" => "cosh", "tanh" => "tanh", "lim" => "lim",
        "limsup" => "limsup", "liminf" => "liminf", "max" => "max", "min" => "min", "sup" => "sup",
        "inf" => "inf", "det" => "det", "dim" => "dim", "ker" => "ker", "deg" => "deg", "gcd" => "gcd",
        "arg" => "arg", "Pr" => "Pr", "hom" => "hom",
        // spaces
        "," => "thin", ";" => "thick", ":" | " " => "med", "quad" => "quad", "qquad" => "#h(2em)",
        "!" => "#h(-0.167em)",
        _ => return None,
    })
}

/// Characters written escaped (and without spaces around them).
fn escaped_char(c: char) -> Option<&'static str> {
    Some(match c {
        '(' => "\\(",
        ')' => "\\)",
        '[' => "\\[",
        ']' => "\\]",
        '|' => "\\|",
        ',' => "\\,",
        ';' => "\\;",
        '/' => "\\/",
        _ => return None,
    })
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    fn skip_space(&mut self) {
        while self.peek() == Some(&Tok::Space) {
            self.i += 1;
        }
    }

    /// Pieces until the end, a `}`, or one of `stop` (not consumed).
    fn list(&mut self, stop: &[&str]) -> Result<Vec<E>, String> {
        let mut out: Vec<E> = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None | Some(Tok::Close) => break,
                Some(Tok::Amp) | Some(Tok::Newline) if !stop.is_empty() => break,
                Some(Tok::Cmd(c)) if stop.contains(&c.as_str()) => break,
                Some(Tok::Sub) | Some(Tok::Sup) => {
                    let base = out.pop().unwrap_or_else(|| atom(""));
                    let e = self.scripts(base)?;
                    out.push(e);
                }
                _ => {
                    if let Some(e) = self.piece()? {
                        out.push(e);
                    }
                }
            }
        }
        Ok(out)
    }

    /// `_x^y` after a base.
    fn scripts(&mut self, base: E) -> Result<E, String> {
        let (mut b, mut sub, mut sup) = match base {
            E::Script { base, sub, sup } => (*base, sub, sup),
            other => (other, None, None),
        };
        loop {
            self.skip_space();
            match self.peek() {
                Some(Tok::Sub) => {
                    self.i += 1;
                    if sub.is_some() {
                        return Err("two subscripts".into());
                    }
                    sub = Some(Box::new(self.argument()?));
                }
                Some(Tok::Sup) => {
                    self.i += 1;
                    let a = self.argument()?;
                    // ^\prime is a prime
                    if let E::Atom { text, .. } = &a
                        && text == "'"
                    {
                        b = append_text(b, "'");
                        continue;
                    }
                    if sup.is_some() {
                        return Err("two superscripts".into());
                    }
                    sup = Some(Box::new(a));
                }
                _ => break,
            }
        }
        if sub.is_none() && sup.is_none() {
            return Ok(b);
        }
        Ok(E::Script { base: Box::new(b), sub, sup })
    }

    /// One argument: a group `{…}` or one piece.
    fn argument(&mut self) -> Result<E, String> {
        self.skip_space();
        match self.peek() {
            Some(Tok::Open) => {
                self.i += 1;
                let items = self.list(&[])?;
                self.expect_close()?;
                Ok(group(items))
            }
            Some(Tok::Char(c)) if c.is_ascii_digit() => {
                // a single digit (TeX takes one character)
                let c = *c;
                self.i += 1;
                Ok(E::Atom { text: c.to_string(), glue: false, num: true })
            }
            _ => self.piece()?.ok_or_else(|| "a missing argument".to_string()),
        }
    }

    fn expect_close(&mut self) -> Result<(), String> {
        if self.peek() == Some(&Tok::Close) {
            self.i += 1;
            Ok(())
        } else {
            Err("an unclosed {".into())
        }
    }

    /// The raw text of a `{…}` argument.
    fn text_arg(&mut self) -> Result<String, String> {
        self.skip_space();
        if self.peek() != Some(&Tok::Open) {
            return Err("an argument in braces".into());
        }
        self.i += 1;
        let mut s = String::new();
        let mut depth = 0;
        while let Some(t) = self.peek().cloned() {
            self.i += 1;
            match t {
                Tok::Open => {
                    depth += 1;
                    s.push('{');
                }
                Tok::Close => {
                    if depth == 0 {
                        return Ok(s);
                    }
                    depth -= 1;
                    s.push('}');
                }
                Tok::Char(c) => s.push(c),
                Tok::Space => s.push(' '),
                Tok::Cmd(c) => {
                    s.push('\\');
                    s.push_str(&c);
                }
                Tok::Sub => s.push('_'),
                Tok::Sup => s.push('^'),
                Tok::Amp => s.push('&'),
                Tok::Newline => s.push_str("\\\\"),
            }
        }
        Err("an unclosed {".into())
    }

    /// The `{…}` of `\text` and its kin: words in quotes, given to `wrap`, with the spaces and the
    /// formulas (`$…$`, where `math` allows them) between them.
    fn text_pieces(&mut self, math: bool, wrap: &dyn Fn(E) -> E) -> Result<E, String> {
        self.skip_space();
        if self.peek() != Some(&Tok::Open) {
            return Err("an argument in braces".into());
        }
        self.i += 1;
        let mut out: Vec<E> = Vec::new();
        let mut s = String::new();
        let flush = |s: &mut String, out: &mut Vec<E>| {
            if !s.is_empty() {
                out.push(wrap(atom(&quote(&typographic(&std::mem::take(s))))));
            }
        };
        loop {
            let t = self.peek().cloned().ok_or("an unclosed {")?;
            match t {
                Tok::Open => {
                    flush(&mut s, &mut out);
                    out.push(self.text_pieces(math, wrap)?);
                    continue;
                }
                Tok::Char('$') => {
                    if !math {
                        return Err("a formula in this text".into());
                    }
                    flush(&mut s, &mut out);
                    self.i += 1;
                    let end = self.t[self.i..].iter().position(|t| *t == Tok::Char('$')).ok_or("an unclosed $")?;
                    let mut p = Parser { t: &self.t[self.i..self.i + end], i: 0, label: None };
                    let items = p.list(&[])?;
                    if p.i < end {
                        return Err("a formula in text".into());
                    }
                    out.push(E::Group(items));
                    self.i += end;
                }
                Tok::Close => {
                    self.i += 1;
                    flush(&mut s, &mut out);
                    if out.is_empty() {
                        out.push(wrap(atom("\"\"")));
                    }
                    return Ok(group(out));
                }
                Tok::Char('~') => s.push('\u{a0}'),
                Tok::Char(c) => s.push(c),
                Tok::Space => s.push(' '),
                Tok::Cmd(c) => match c.as_str() {
                    "," | ";" | ":" | "!" => {
                        flush(&mut s, &mut out);
                        out.push(atom(symbol(&c).expect("a space")));
                    }
                    "{" | "}" | "_" | "#" | "&" | "$" | "%" | " " => s.push_str(&c),
                    _ => return Err(format!("\\{c} in text")),
                },
                Tok::Sub => s.push('_'),
                Tok::Sup => s.push('^'),
                Tok::Amp => s.push('&'),
                Tok::Newline => return Err("a line break in text".into()),
            }
            self.i += 1;
        }
    }

    /// The name in `\operatorname{…}`: spaces are only those written as commands.
    fn operator_name(&mut self) -> Result<String, String> {
        self.skip_space();
        if self.peek() != Some(&Tok::Open) {
            return Err("an argument in braces".into());
        }
        self.i += 1;
        let mut s = String::new();
        loop {
            let t = self.peek().cloned().ok_or("an unclosed {")?;
            match t {
                Tok::Open => {
                    s.push_str(&self.operator_name()?);
                    continue;
                }
                Tok::Close => {
                    self.i += 1;
                    return Ok(s);
                }
                Tok::Char('~') => s.push('\u{a0}'),
                Tok::Char(c) => s.push(c),
                Tok::Space => {}
                Tok::Cmd(c) => match c.as_str() {
                    "," => s.push('\u{2006}'),
                    ";" => s.push('\u{2005}'),
                    " " => s.push('\u{a0}'),
                    "!" => s.push('\u{200a}'),
                    "{" | "}" | "%" => s.push_str(&c),
                    "mathrm" => {}
                    _ => return Err(format!("\\{c} in an operator's name")),
                },
                _ => return Err("a script in an operator's name".into()),
            }
            self.i += 1;
        }
    }

    fn piece(&mut self) -> Result<Option<E>, String> {
        let Some(t) = self.peek().cloned() else { return Ok(None) };
        self.i += 1;
        Ok(Some(match t {
            Tok::Open => {
                let items = self.list(&[])?;
                self.expect_close()?;
                E::Group(items)
            }
            Tok::Char(c) if c.is_ascii_digit() => {
                let mut s = c.to_string();
                while let Some(Tok::Char(d)) = self.peek() {
                    if d.is_ascii_digit() {
                        s.push(*d);
                        self.i += 1;
                    } else if *d == '.'
                        && matches!(self.t.get(self.i + 1), Some(Tok::Char(x)) if x.is_ascii_digit())
                    {
                        s.push('.');
                        self.i += 1;
                    } else {
                        break;
                    }
                }
                E::Atom { text: s, glue: false, num: true }
            }
            Tok::Char('.') if matches!(self.peek(), Some(Tok::Char(d)) if d.is_ascii_digit()) => {
                let mut s = String::from(".");
                while let Some(Tok::Char(d)) = self.peek() {
                    if !d.is_ascii_digit() {
                        break;
                    }
                    s.push(*d);
                    self.i += 1;
                }
                E::Atom { text: s, glue: false, num: true }
            }
            Tok::Char(c) if c.is_alphabetic() => atom(&c.to_string()),
            Tok::Char('\'') => {
                let mut s = String::from("'");
                while self.peek() == Some(&Tok::Char('\'')) {
                    s.push('\'');
                    self.i += 1;
                }
                E::Atom { text: s, glue: true, num: false }
            }
            Tok::Char('~') => atom("med"),
            Tok::Char('"') => return Err("a quote in math".into()),
            Tok::Char(c) => match escaped_char(c) {
                Some(e) => glued(e),
                None => atom(&c.to_string()),
            },
            Tok::Cmd(name) => return self.command(&name),
            Tok::Close | Tok::Sub | Tok::Sup | Tok::Amp | Tok::Newline | Tok::Space => {
                return Err("unexpected".into());
            }
        }))
    }

    fn command(&mut self, name: &str) -> Result<Option<E>, String> {
        let fun = |n: &str, a: E| E::Func(n.into(), vec![a]);
        Ok(Some(match name {
            "label" => {
                let l = self.text_arg()?;
                self.label = Some(l);
                return Ok(None);
            }
            "tag" | "tag*" => {
                self.text_arg()?;
                return Ok(None);
            }
            "nonumber" | "notag" | "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits"
            | "allowbreak" => return Ok(None),
            "frac" | "dfrac" | "tfrac" => {
                let a = self.argument()?;
                let b = self.argument()?;
                E::Frac(Box::new(a), Box::new(b))
            }
            "binom" => {
                let a = self.argument()?;
                let b = self.argument()?;
                E::Func("binom".into(), vec![a, b])
            }
            "sqrt" => {
                self.skip_space();
                if self.peek() == Some(&Tok::Char('[')) {
                    self.i += 1;
                    let mut idx = Vec::new();
                    while let Some(t) = self.peek() {
                        if *t == Tok::Char(']') {
                            break;
                        }
                        if let Some(e) = self.piece()? {
                            idx.push(e);
                        }
                    }
                    self.i += 1;
                    let x = self.argument()?;
                    E::Func("root".into(), vec![group(idx), x])
                } else {
                    let x = self.argument()?;
                    fun("sqrt", x)
                }
            }
            "hat" => fun("hat", self.argument()?),
            "bar" => fun("macron", self.argument()?),
            "tilde" => fun("tilde", self.argument()?),
            "vec" => fun("arrow", self.argument()?),
            "dot" => fun("dot", self.argument()?),
            "ddot" => fun("dot.double", self.argument()?),
            "overline" => fun("overline", self.argument()?),
            "underline" => fun("underline", self.argument()?),
            "check" => fun("caron", self.argument()?),
            "breve" => fun("breve", self.argument()?),
            "acute" => fun("acute", self.argument()?),
            "grave" => fun("grave", self.argument()?),
            "underbrace" | "overbrace" => {
                let x = self.argument()?;
                self.skip_space();
                let want = if name == "underbrace" { Tok::Sub } else { Tok::Sup };
                if self.peek() == Some(&want) {
                    self.i += 1;
                    let n = self.argument()?;
                    E::Func(name.into(), vec![x, n])
                } else {
                    fun(name, x)
                }
            }
            "mathbb" => fun("bb", self.argument()?),
            "mathcal" => fun("cal", self.argument()?),
            "mathfrak" => fun("frak", self.argument()?),
            "mathsf" => fun("sans", self.argument()?),
            "mathtt" => fun("mono", self.argument()?),
            "mathit" => fun("italic", self.argument()?),
            "mathrm" => fun("upright", self.argument()?),
            "mathbf" => E::Func("upright".into(), vec![fun("bold", self.argument()?)]),
            "boldsymbol" | "bm" => fun("bold", self.argument()?),
            "text" | "textrm" | "mbox" | "textnormal" => {
                self.text_pieces(true, &|e| E::Func("upright".into(), vec![e]))?
            }
            "textit" => {
                self.text_pieces(false, &|e| E::Func("italic".into(), vec![e]))?
            }
            "textbf" => {
                self.text_pieces(false, &|e| E::Func("bold".into(), vec![e]))?
            }
            "operatorname" | "operatorname*" => {
                let s = self.operator_name()?;
                atom(&quote(&s))
            }
            "underset" | "overset" | "stackrel" => {
                let s = self.argument()?;
                let b = self.argument()?;
                let (sub, sup) = if name == "underset" { (Some(Box::new(s)), None) } else { (None, Some(Box::new(s))) };
                // a script on the last piece of the base
                match b {
                    E::Group(mut items) if !items.is_empty() => {
                        let last = items.pop().expect("one piece");
                        items.push(E::Script { base: Box::new(last), sub, sup });
                        E::Group(items)
                    }
                    other => E::Script { base: Box::new(other), sub, sup },
                }
            }
            "left" => return self.delimited().map(Some),
            "begin" => return self.environment().map(Some),
            "{" => atom("{"),
            "}" => atom("}"),
            "|" => atom("parallel"),
            "#" => glued("\\#"),
            "$" => glued("\\$"),
            "%" => atom("%"),
            "&" => atom("&"),
            "_" => atom("_"),
            "vert" => glued("\\|"),
            "setminus" => glued("\\\\"),
            "cdotp" => atom("dot.c"),
            _ => match symbol(name) {
                Some(s) => atom(s),
                None => return Err(format!("\\{name} is not known")),
            },
        }))
    }

    fn delimiter(&mut self) -> Result<String, String> {
        self.skip_space();
        let t = self.peek().cloned().ok_or("a missing delimiter")?;
        self.i += 1;
        Ok(match t {
            Tok::Char(c) => c.to_string(),
            Tok::Cmd(c) if c == "{" || c == "}" => c,
            Tok::Cmd(c) if c == "|" => "‖".into(),
            Tok::Cmd(c) if c == "langle" => "chevron.l".into(),
            Tok::Cmd(c) if c == "rangle" => "chevron.r".into(),
            Tok::Cmd(c) if c == "lvert" || c == "rvert" || c == "vert" => "|".into(),
            _ => return Err("an unknown delimiter".into()),
        })
    }

    fn delimited(&mut self) -> Result<E, String> {
        let open = self.delimiter()?;
        let inner = self.list(&["right"])?;
        if self.peek() != Some(&Tok::Cmd("right".into())) {
            return Err("\\left without \\right".into());
        }
        self.i += 1;
        let close = self.delimiter()?;
        let open = if open == "." { String::new() } else { open };
        let close = if close == "." { String::new() } else { close };
        Ok(E::Delim(open, inner, close))
    }

    fn environment(&mut self) -> Result<E, String> {
        let env = self.text_arg()?;
        if env == "array" {
            self.text_arg()?; // column spec
        }
        let mut rows: Vec<Vec<Vec<E>>> = Vec::new();
        let mut row: Vec<Vec<E>> = Vec::new();
        loop {
            let cell = self.list(&["end"])?;
            row.push(cell);
            match self.peek() {
                Some(Tok::Amp) => {
                    self.i += 1;
                }
                Some(Tok::Newline) => {
                    self.i += 1;
                    rows.push(std::mem::take(&mut row));
                }
                Some(Tok::Cmd(c)) if c == "end" => {
                    self.i += 1;
                    let end = self.text_arg()?;
                    if end != env {
                        return Err("mismatched environment".into());
                    }
                    if !(row.len() == 1 && row[0].is_empty()) {
                        rows.push(row);
                    }
                    break;
                }
                _ => return Err(format!("cannot read the {env} environment")),
            }
        }
        let kind = match env.as_str() {
            "cases" => "cases",
            "pmatrix" => "mat(",
            "bmatrix" => "mat[",
            "Bmatrix" => "mat{",
            "vmatrix" => "mat|",
            "Vmatrix" => "mat‖",
            "matrix" | "aligned" | "align" | "align*" | "array" | "split" | "gathered" | "alignedat" => "",
            _ => return Err(format!("the {env} environment is not known")),
        };
        Ok(E::Table(kind.into(), rows))
    }
}

fn group(mut items: Vec<E>) -> E {
    if items.len() == 1 {
        items.pop().expect("one piece")
    } else {
        E::Group(items)
    }
}

fn append_text(e: E, s: &str) -> E {
    match e {
        E::Atom { text, glue, num } => E::Atom { text: text + s, glue, num },
        other => E::Group(vec![other, glued(s)]),
    }
}

/// Quotation marks and dashes as TeX's text writes them.
fn typographic(s: &str) -> String {
    s.replace("``", "“").replace("''", "”").replace('`', "‘").replace('\'', "’").replace("---", "—").replace("--", "–")
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Pieces written with spaces between them, except around escaped symbols.
fn write_list(items: &[E]) -> String {
    let mut parts: Vec<Part> = Vec::new();
    for e in items {
        flatten(e, &mut parts);
    }
    join(&parts)
}

/// A written piece and whether it takes no space on its left / right.
struct Part {
    text: String,
    left: bool,
    right: bool,
}

fn join(parts: &[Part]) -> String {
    let mut s = String::new();
    let mut prev_right = true;
    for p in parts {
        if p.text.is_empty() {
            continue;
        }
        if !s.is_empty() && !prev_right && !p.left {
            s.push(' ');
        }
        s.push_str(&p.text);
        prev_right = p.right;
    }
    s
}

fn flatten(e: &E, out: &mut Vec<Part>) {
    match e {
        E::Group(items) => {
            for i in items {
                flatten(i, out);
            }
        }
        E::Atom { glue, .. } => out.push(Part { text: write(e), left: *glue, right: *glue }),
        // a script on an escaped symbol keeps the symbol's left side only: `\)^2 x`
        E::Script { base, .. } => out.push(Part { text: write(e), left: is_glue(base), right: false }),
        _ => out.push(Part { text: write(e), left: false, right: false }),
    }
}

fn is_glue(e: &E) -> bool {
    matches!(e, E::Atom { glue: true, .. })
}

/// One piece standing alone (a script, a fraction's part): needs no parentheses.
fn simple(e: &E) -> bool {
    match e {
        E::Atom { text, .. } => !text.contains(' '),
        E::Func(..) | E::Delim(..) => false,
        E::Script { base, .. } => matches!(**base, E::Atom { .. }),
        _ => false,
    }
}

fn script_text(e: &E) -> String {
    match e {
        E::Atom { .. } => write(e),
        E::Group(items) if items.is_empty() => "()".into(),
        _ => format!("({})", write_list(std::slice::from_ref(e))),
    }
}

fn write(e: &E) -> String {
    match e {
        E::Atom { text, .. } => text.clone(),
        E::Group(items) => write_list(items),
        E::Script { base, sub, sup } => {
            let mut s = write(base);
            if s.is_empty() {
                // Typst needs something for a script to hang on
                s = if matches!(**base, E::Group(_)) { "zws".into() } else { "\"\"".into() };
            }
            if let Some(x) = sub {
                s.push('_');
                s.push_str(&script_text(x));
            }
            if let Some(x) = sup {
                s.push('^');
                s.push_str(&script_text(x));
            }
            s
        }
        E::Frac(a, b) => {
            if simple(a) && simple(b) {
                format!("{} / {}", write(a), write(b))
            } else {
                format!("frac({}, {})", write_list(std::slice::from_ref(a)), write_list(std::slice::from_ref(b)))
            }
        }
        E::Func(name, args) => {
            let a: Vec<String> = args.iter().map(|x| write_list(std::slice::from_ref(x))).collect();
            format!("{name}({})", a.join(", "))
        }
        E::Delim(open, inner, close) => {
            let body = write_list(inner);
            if open == "|" && close == "|" {
                return format!("lr(|{body}|)");
            }
            let o = if open == "|" { "\\|".to_string() } else { open.clone() };
            let c = if close == "|" { "\\|".to_string() } else { close.clone() };
            format!("{o}{body}{c}")
        }
        E::Table(kind, rows) => {
            let cell = |c: &Vec<E>| write_list(c);
            if kind == "cases" {
                let rs: Vec<String> =
                    rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(" & ")).collect();
                format!("cases(delim: \"{{\", {})", rs.join(", "))
            } else if let Some(d) = kind.strip_prefix("mat") {
                let delim = match d {
                    "|" => "||".to_string(),
                    other => other.to_string(),
                };
                let rs: Vec<String> =
                    rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join(", ")).collect();
                format!("mat(delim: \"{delim}\", {})", rs.join("; "))
            } else {
                let rs: Vec<String> = rows
                    .iter()
                    .map(|r| r.iter().map(cell).collect::<Vec<_>>().join(" & "))
                    .collect();
                rs.join("\\\n")
            }
        }
    }
}
