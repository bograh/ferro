//! Compact S-expression printer for the AST, used by parser tests.

use crate::Interner;
use crate::ast::*;

pub fn dump_module(m: &Module, interner: &Interner) -> String {
    let d = Dumper { m, interner };
    let imports = m.imports.iter().map(|import| d.import(import));
    imports
        .chain(m.items.iter().map(|item| d.item(item)))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn dump_expr(m: &Module, interner: &Interner, id: ExprId) -> String {
    Dumper { m, interner }.expr(id)
}

struct Dumper<'a> {
    m: &'a Module,
    interner: &'a Interner,
}

impl Dumper<'_> {
    fn name(&self, sym: crate::Symbol) -> &str {
        self.interner.get(sym)
    }

    fn path(&self, path: Path) -> String {
        match path.package {
            Some(p) => format!("{}.{}", self.name(p.sym), self.name(path.name.sym)),
            None => self.name(path.name.sym).to_string(),
        }
    }

    fn import(&self, import: &Import) -> String {
        let path: Vec<&str> = import.path.iter().map(|p| self.name(p.sym)).collect();
        let alias = import.alias.map(|a| format!(" as {}", self.name(a.sym)));
        format!("(import {}{})", path.join("."), alias.unwrap_or_default())
    }

    fn field(&self, f: &FieldDecl) -> String {
        let (name, ty) = (self.name(f.name.sym), self.ty(&f.ty));
        format!("({}{name}: {ty})", public(f.public))
    }

    fn item(&self, item: &Item) -> String {
        match item {
            Item::Struct(st) => {
                let mut parts = vec![format!(
                    "{}struct {}{}",
                    public(st.public),
                    self.name(st.name.sym),
                    self.generics(&st.generics)
                )];
                parts.extend(st.fields.iter().map(|f| self.field(f)));
                format!("({})", parts.join(" "))
            }
            Item::Enum(en) => {
                let mut parts = vec![format!(
                    "{}enum {}{}",
                    public(en.public),
                    self.name(en.name.sym),
                    self.generics(&en.generics)
                )];
                parts.extend(en.variants.iter().map(|v| {
                    if v.fields.is_empty() {
                        return self.name(v.name.sym).to_string();
                    }
                    let mut vp = vec![self.name(v.name.sym).to_string()];
                    vp.extend(v.fields.iter().map(|f| self.field(f)));
                    format!("({})", vp.join(" "))
                }));
                format!("({})", parts.join(" "))
            }
            Item::Impl(imp) => {
                let of = imp.trait_name.map(|t| format!("{} for ", self.path(t)));
                let mut parts = vec![format!(
                    "impl{} {}{}",
                    self.generics(&imp.generics),
                    of.unwrap_or_default(),
                    self.ty(&imp.ty)
                )];
                parts.extend(imp.fns.iter().map(|f| self.func(f)));
                format!("({})", parts.join(" "))
            }
            Item::Trait(t) => {
                let mut parts = vec![format!(
                    "{}trait {}",
                    public(t.public),
                    self.name(t.name.sym)
                )];
                parts.extend(t.fns.iter().map(|f| self.func(f)));
                format!("({})", parts.join(" "))
            }
            Item::Fn(f) => self.func(f),
        }
    }

    /// `[T: A + B, U]`, or nothing without parameters.
    fn generics(&self, params: &[GenericParam]) -> String {
        if params.is_empty() {
            return String::new();
        }
        let params: Vec<String> = params
            .iter()
            .map(|p| {
                let name = self.name(p.name.sym);
                if p.bounds.is_empty() {
                    return name.to_string();
                }
                let bounds: Vec<String> = p.bounds.iter().map(|b| self.path(*b)).collect();
                format!("{name}: {}", bounds.join(" + "))
            })
            .collect();
        format!("[{}]", params.join(", "))
    }

    fn func(&self, f: &FnDecl) -> String {
        let mut params: Vec<String> = f
            .receiver
            .iter()
            .map(|r| match r.kind {
                ReceiverKind::Value => "self".to_string(),
                ReceiverKind::Ref => "&self".to_string(),
                ReceiverKind::RefMut => "&mut self".to_string(),
            })
            .collect();
        params.extend(
            f.params
                .iter()
                .map(|p| format!("{}: {}", self.name(p.name.sym), self.ty(&p.ty))),
        );
        let ret = f
            .ret
            .as_ref()
            .map(|t| format!(" -> {}", self.ty(t)))
            .unwrap_or_default();
        let body = f.body.as_ref().map(|b| format!(" {}", self.block(b)));
        format!(
            "({}fn {}{} ({}){}{})",
            public(f.public),
            self.name(f.name.sym),
            self.generics(&f.generics),
            params.join(" "),
            ret,
            body.unwrap_or_default()
        )
    }

    fn ty(&self, t: &TypeExpr) -> String {
        match &t.kind {
            TypeExprKind::Named(path) => self.path(*path),
            TypeExprKind::Unit => "()".to_string(),
            TypeExprKind::Tuple(elems) => {
                let elems: Vec<String> = elems.iter().map(|t| self.ty(t)).collect();
                if elems.len() == 1 {
                    format!("({},)", elems[0])
                } else {
                    format!("({})", elems.join(", "))
                }
            }
            TypeExprKind::Ref(false, inner) => format!("&{}", self.ty(inner)),
            TypeExprKind::Ref(true, inner) => format!("&mut {}", self.ty(inner)),
            TypeExprKind::Generic(name, args) => {
                let args: Vec<String> = args.iter().map(|t| self.ty(t)).collect();
                format!("{}[{}]", self.path(*name), args.join(", "))
            }
            TypeExprKind::Fn {
                mutable,
                params,
                ret,
            } => {
                let kw = if *mutable { "mut fn" } else { "fn" };
                let params: Vec<String> = params.iter().map(|t| self.ty(t)).collect();
                let ret = ret
                    .as_ref()
                    .map(|t| format!(" -> {}", self.ty(t)))
                    .unwrap_or_default();
                format!("{kw}({}){ret}", params.join(", "))
            }
            TypeExprKind::Dyn(name) => format!("dyn {}", self.path(*name)),
            TypeExprKind::Never => "!".to_string(),
        }
    }

    fn block(&self, b: &Block) -> String {
        let mut parts: Vec<String> = b.stmts.iter().map(|s| self.stmt(s)).collect();
        if let Some(t) = b.tail {
            parts.push(format!("=> {}", self.expr(t)));
        }
        if parts.is_empty() {
            "(block)".to_string()
        } else {
            format!("(block {})", parts.join(" "))
        }
    }

    fn stmt(&self, s: &Stmt) -> String {
        match s {
            Stmt::Let {
                pat,
                mutable,
                ty,
                init,
                ..
            } => {
                let kw = if *mutable { "var" } else { "let" };
                let ty = ty
                    .as_ref()
                    .map(|t| format!(": {}", self.ty(t)))
                    .unwrap_or_default();
                format!("({kw} {}{ty} {})", self.pat(*pat), self.expr(*init))
            }
            Stmt::Expr(e) => format!("{};", self.expr(*e)),
        }
    }

    fn pat(&self, id: PatId) -> String {
        match &self.m.pat(id).kind {
            PatKind::Wild => "_".to_string(),
            PatKind::Binding(name, false) => self.name(name.sym).to_string(),
            PatKind::Binding(name, true) => format!("(var {})", self.name(name.sym)),
            PatKind::Tuple(elems) => {
                let mut parts = vec!["tuple".to_string()];
                parts.extend(elems.iter().map(|p| self.pat(*p)));
                format!("({})", parts.join(" "))
            }
            PatKind::Lit(l) => lit(*l),
            PatKind::Range(lo, hi) => format!("{}..={}", lit(*lo), lit(*hi)),
            PatKind::Variant {
                enum_name,
                name,
                args,
            } => {
                let mut head = String::new();
                if let Some(e) = enum_name {
                    head = format!("{}.", self.path(*e));
                }
                head.push_str(self.name(name.sym));
                match args {
                    None => head,
                    Some(args) => {
                        let mut parts = vec![head];
                        parts.extend(args.iter().map(|p| self.pat(*p)));
                        format!("({})", parts.join(" "))
                    }
                }
            }
            PatKind::Struct { name, fields, rest } => {
                let mut parts = vec![format!("struct {}", self.path(*name))];
                parts.extend(
                    fields
                        .iter()
                        .map(|f| format!("({} {})", self.name(f.name.sym), self.pat(f.pat))),
                );
                if *rest {
                    parts.push("..".to_string());
                }
                format!("({})", parts.join(" "))
            }
            PatKind::Or(alts) => {
                let mut parts = vec!["|".to_string()];
                parts.extend(alts.iter().map(|p| self.pat(*p)));
                format!("({})", parts.join(" "))
            }
        }
    }

    fn expr(&self, id: ExprId) -> String {
        match &self.m.expr(id).kind {
            ExprKind::Int(v) => v.to_string(),
            ExprKind::Float(v) => format!("{v:?}"),
            ExprKind::Bool(v) => v.to_string(),
            ExprKind::Char(c) => format!("{c:?}"),
            ExprKind::Str(s) => format!("{s:?}"),
            ExprKind::Unit => "()".to_string(),
            ExprKind::Name(s) => self.name(*s).to_string(),
            ExprKind::Unary(op, a) => format!("({} {})", op.as_str(), self.expr(*a)),
            ExprKind::Ref(false, a) => format!("(& {})", self.expr(*a)),
            ExprKind::Ref(true, a) => format!("(&mut {})", self.expr(*a)),
            ExprKind::Deref(a) => format!("(* {})", self.expr(*a)),
            ExprKind::Binary(op, a, b) => {
                format!("({} {} {})", op.as_str(), self.expr(*a), self.expr(*b))
            }
            ExprKind::Assign(op, a, b) => {
                let op = op.map(|o| o.as_str()).unwrap_or("");
                format!("({op}= {} {})", self.expr(*a), self.expr(*b))
            }
            ExprKind::Call(f, args) => {
                let mut parts = vec!["call".to_string(), self.expr(*f)];
                parts.extend(args.iter().map(|a| self.expr(*a)));
                format!("({})", parts.join(" "))
            }
            ExprKind::MethodCall(recv, name, args) => {
                let mut parts = vec![
                    "method".to_string(),
                    self.expr(*recv),
                    self.name(name.sym).to_string(),
                ];
                parts.extend(args.iter().map(|a| self.expr(*a)));
                format!("({})", parts.join(" "))
            }
            ExprKind::Field(base, name) => {
                format!("(. {} {})", self.expr(*base), self.name(name.sym))
            }
            ExprKind::Tuple(elems) => {
                let mut parts = vec!["tuple".to_string()];
                parts.extend(elems.iter().map(|e| self.expr(*e)));
                format!("({})", parts.join(" "))
            }
            ExprKind::StructLit(name, fields) => {
                let mut parts = vec![format!("struct-lit {}", self.expr(*name))];
                parts.extend(
                    fields
                        .iter()
                        .map(|f| format!("({} {})", self.name(f.name.sym), self.expr(f.value))),
                );
                format!("({})", parts.join(" "))
            }
            ExprKind::TupleField(base, index, _) => format!("(.{index} {})", self.expr(*base)),
            ExprKind::Try(a) => format!("(? {})", self.expr(*a)),
            ExprKind::Index(base, index) => {
                format!("(index {} {})", self.expr(*base), self.expr(*index))
            }
            ExprKind::TypeArgs(base, args) => {
                let mut parts = vec!["type-args".to_string(), self.expr(*base)];
                parts.extend(args.iter().map(|a| self.expr(*a)));
                format!("({})", parts.join(" "))
            }
            ExprKind::Type(t) => format!("(type {})", self.ty(t)),
            ExprKind::Closure(c) => {
                let params: Vec<String> = c
                    .params
                    .iter()
                    .map(|p| {
                        let name = p.name.map_or("_", |n| self.name(n.sym));
                        let name = if p.mutable {
                            format!("(var {name})")
                        } else {
                            name.to_string()
                        };
                        match &p.ty {
                            Some(t) => format!("{name}: {}", self.ty(t)),
                            None => name.to_string(),
                        }
                    })
                    .collect();
                let ret = c
                    .ret
                    .as_ref()
                    .map(|t| format!(" -> {}", self.ty(t)))
                    .unwrap_or_default();
                format!(
                    "(closure ({}){ret} {})",
                    params.join(" "),
                    self.expr(c.body)
                )
            }
            ExprKind::Go(e) => format!("(go {})", self.expr(*e)),
            ExprKind::VecLit(elems) => {
                let mut parts = vec!["vec".to_string()];
                parts.extend(elems.iter().map(|e| self.expr(*e)));
                format!("({})", parts.join(" "))
            }
            ExprKind::If(c, then, els) => match els {
                Some(e) => format!(
                    "(if {} {} {})",
                    self.expr(*c),
                    self.block(then),
                    self.expr(*e)
                ),
                None => format!("(if {} {})", self.expr(*c), self.block(then)),
            },
            ExprKind::IfLet(p, scrut, then, els) => {
                let head = format!(
                    "if-let {} {} {}",
                    self.pat(*p),
                    self.expr(*scrut),
                    self.block(then)
                );
                match els {
                    Some(e) => format!("({head} {})", self.expr(*e)),
                    None => format!("({head})"),
                }
            }
            ExprKind::WhileLet(p, scrut, body) => format!(
                "(while-let {} {} {})",
                self.pat(*p),
                self.expr(*scrut),
                self.block(body)
            ),
            ExprKind::For(p, target, body) => {
                let target = match target {
                    ForTarget::Range(lo, hi, inclusive) => {
                        let dots = if *inclusive { "..=" } else { ".." };
                        format!("({dots} {} {})", self.expr(*lo), self.expr(*hi))
                    }
                    ForTarget::Expr(e) => self.expr(*e),
                };
                format!("(for {} {target} {})", self.pat(*p), self.block(body))
            }
            ExprKind::Match(scrut, arms) => {
                let mut parts = vec![format!("match {}", self.expr(*scrut))];
                for arm in arms {
                    let guard = arm
                        .guard
                        .map(|g| format!(" if {}", self.expr(g)))
                        .unwrap_or_default();
                    parts.push(format!(
                        "({}{guard} => {})",
                        self.pat(arm.pat),
                        self.expr(arm.body)
                    ));
                }
                format!("({})", parts.join(" "))
            }
            ExprKind::Select(arms) => {
                let mut parts = vec!["select".to_string()];
                for arm in arms {
                    let head = match &arm.kind {
                        SelectArmKind::Recv(p, e) => {
                            format!("{} = {}", self.pat(*p), self.expr(*e))
                        }
                        SelectArmKind::Default => "default".to_string(),
                        SelectArmKind::Other(e) => self.expr(*e),
                    };
                    parts.push(format!("({head} => {})", self.expr(arm.body)));
                }
                format!("({})", parts.join(" "))
            }
            ExprKind::While(c, body) => format!("(while {} {})", self.expr(*c), self.block(body)),
            ExprKind::Loop(body) => format!("(loop {})", self.block(body)),
            ExprKind::Block(b) => self.block(b),
            ExprKind::Break(v) => match v {
                Some(v) => format!("(break {})", self.expr(*v)),
                None => "(break)".to_string(),
            },
            ExprKind::Continue => "(continue)".to_string(),
            ExprKind::Return(v) => match v {
                Some(v) => format!("(return {})", self.expr(*v)),
                None => "(return)".to_string(),
            },
            ExprKind::Error => "<error>".to_string(),
        }
    }
}

fn public(public: bool) -> &'static str {
    if public { "pub " } else { "" }
}

fn lit(l: PatLit) -> String {
    match l {
        PatLit::Int(v) => v.to_string(),
        PatLit::Char(c) => format!("{c:?}"),
        PatLit::Bool(b) => b.to_string(),
    }
}
