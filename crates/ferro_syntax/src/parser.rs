//! Recursive-descent parser with Pratt-style binary expressions.
//!
//! Error handling: every `parse_*` function returns `Option`. `None` means an
//! error was already reported; the caller recovers by skipping to the next
//! statement (`recover_stmt`) or item (`recover_item`).

use ferro_diag::{Diagnostic, Diagnostics, SourceFile, Span};

use crate::ast::*;
use crate::lexer::lex;
use crate::token::{Token, TokenKind};
use crate::{Interner, Symbol};

/// Lex and parse a whole file.
pub fn parse(file: &SourceFile, interner: &mut Interner, diags: &mut Diagnostics) -> Module {
    let tokens = lex(&file.text, interner, diags);
    let underscore = interner.intern("_");
    let self_value = interner.intern("self");
    let self_type = interner.intern("Self");
    let mut_sym = interner.intern("mut");
    let vec_sym = interner.intern("vec");
    Parser {
        tokens,
        pos: 0,
        module: Module::default(),
        diags,
        underscore,
        self_value,
        self_type,
        mut_sym,
        vec_sym,
        no_struct_lit: false,
    }
    .parse_module()
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    module: Module,
    diags: &'a mut Diagnostics,
    /// The symbol for `_`, which is a wildcard pattern rather than a name.
    underscore: Symbol,
    /// The symbols for `self` and `Self`, which are keywords in the lexer but
    /// names in the AST.
    self_value: Symbol,
    self_type: Symbol,
    mut_sym: Symbol,
    /// The symbol for `vec`: `vec[` always starts a vector literal.
    vec_sym: Symbol,
    /// Set while parsing the condition of `if`/`while`, where `x {` starts
    /// the body rather than a struct literal (as in Rust).
    no_struct_lit: bool,
}

impl Parser<'_> {
    // ----- token helpers -------------------------------------------------

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    /// The token `n` positions ahead (`peek_at(0)` is `peek()`).
    fn peek_at(&self, n: usize) -> &TokenKind {
        let i = (self.pos + n).min(self.tokens.len() - 1);
        &self.tokens[i].kind
    }

    fn peek_span(&self) -> Span {
        self.tokens[self.pos].span
    }

    /// The span of the last token consumed.
    fn prev_span(&self) -> Span {
        self.tokens[self.pos.saturating_sub(1)].span
    }

    fn bump(&mut self) -> Token {
        let tok = self.tokens[self.pos].clone();
        if tok.kind != TokenKind::Eof {
            self.pos += 1;
        }
        tok
    }

    fn at(&self, kind: &TokenKind) -> bool {
        self.peek() == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn skip_newlines(&mut self) {
        while self.at(&TokenKind::Newline) {
            self.bump();
        }
    }

    fn error_expected(&mut self, what: &str) {
        let found = self.peek().describe();
        let span = self.peek_span();
        self.diags.push(
            Diagnostic::error("E0101", format!("expected {what}, found {found}")).primary(span, ""),
        );
    }

    fn expect(&mut self, kind: TokenKind) -> Option<Span> {
        if self.at(&kind) {
            Some(self.bump().span)
        } else {
            self.error_expected(&kind.describe());
            None
        }
    }

    fn expect_ident(&mut self, what: &str) -> Option<Ident> {
        if let TokenKind::Ident(sym) = *self.peek() {
            let span = self.bump().span;
            Some(Ident { sym, span })
        } else {
            self.error_expected(what);
            None
        }
    }

    fn alloc(&mut self, kind: ExprKind, span: Span) -> ExprId {
        self.module.alloc(kind, span)
    }

    fn span_of(&self, id: ExprId) -> Span {
        self.module.expr(id).span
    }

    // ----- recovery ------------------------------------------------------

    /// Skip to the end of the current statement: a newline or `;` at nesting
    /// depth 0 (consumed), or a `}` that closes the enclosing block (not consumed).
    fn recover_stmt(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                TokenKind::Eof => return,
                TokenKind::Newline | TokenKind::Semi if depth == 0 => {
                    self.bump();
                    return;
                }
                TokenKind::RBrace if depth == 0 => return,
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// Skip to the next item keyword (`fn`, `type`, `impl`) or end of file.
    fn recover_item(&mut self) {
        self.bump();
        while !matches!(
            self.peek(),
            TokenKind::Fn | TokenKind::Type | TokenKind::Impl | TokenKind::Eof
        ) {
            self.bump();
        }
    }

    /// The index of the token that closes the `{` at token index `open`,
    /// or of the end of file if it isn't closed.
    fn matching_brace(&self, open: usize) -> usize {
        let mut depth = 0usize;
        for (i, tok) in self.tokens.iter().enumerate().skip(open) {
            match tok.kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return i;
                    }
                }
                _ => {}
            }
        }
        self.tokens.len() - 1
    }

    /// The index of the token that closes the bracket at token index `open`.
    /// `None` if it isn't closed, or if a bracket in between isn't.
    fn closing_bracket(&self, open: usize) -> Option<usize> {
        let mut closers = vec![];
        for (i, tok) in self.tokens.iter().enumerate().skip(open) {
            match tok.kind {
                TokenKind::LParen => closers.push(TokenKind::RParen),
                TokenKind::LBracket => closers.push(TokenKind::RBracket),
                TokenKind::LBrace => closers.push(TokenKind::RBrace),
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    if closers.pop().as_ref() != Some(&tok.kind) {
                        return None;
                    }
                    if closers.is_empty() {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// After an error inside an `impl` body that ends at token index
    /// `close`: skip to the next `fn` in the body, or to its closing `}`.
    fn recover_in_impl(&mut self, close: usize) {
        if self.pos < close {
            self.bump();
        }
        while self.pos < close && !self.at(&TokenKind::Fn) {
            self.bump();
        }
        if self.pos > close {
            // The error was past the end of the body (it wasn't closed).
            self.pos = close;
        }
    }

    /// Runs `f` with struct literals allowed or not, restoring the old
    /// setting afterwards.
    fn with_struct_lits<T>(&mut self, allowed: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.no_struct_lit;
        self.no_struct_lit = !allowed;
        let result = f(self);
        self.no_struct_lit = saved;
        result
    }

    // ----- items ---------------------------------------------------------

    fn parse_module(mut self) -> Module {
        loop {
            self.skip_newlines();
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::Fn => match self.parse_fn() {
                    Some(f) => self.module.items.push(Item::Fn(f)),
                    None => self.recover_item(),
                },
                TokenKind::Type => match self.parse_type_decl() {
                    Some(item) => self.module.items.push(item),
                    None => self.recover_item(),
                },
                TokenKind::Impl => match self.parse_impl() {
                    Some(item) => self.module.items.push(item),
                    None => self.recover_item(),
                },
                _ => {
                    self.error_expected("an item (`fn`, `type` or `impl`)");
                    self.recover_item();
                }
            }
        }
        self.module
    }

    /// `[T: A + B, U]` after the name of a function or type, or after
    /// `impl`; nothing without brackets.
    ///
    /// An error in the brackets doesn't lose the item, whose uses would then
    /// be errors too. `resume` tells whether the rest of the header starts
    /// at the current token, for when the `]` is missing. `None`: the rest
    /// wasn't found.
    fn parse_generics(&mut self, resume: impl Fn(&Self) -> bool) -> Option<Vec<GenericParam>> {
        let mut params = vec![];
        if !self.at(&TokenKind::LBracket) {
            return Some(params);
        }
        let open = self.pos;
        self.bump();
        loop {
            self.skip_newlines();
            if self.at(&TokenKind::RBracket) {
                self.bump();
                if params.is_empty() {
                    let span = self.tokens[open].span.to(self.prev_span());
                    self.diags.push(
                        Diagnostic::error("E0101", "empty type parameter list")
                            .primary(span, "expected a type parameter")
                            .hint("name one, as in `[T]`, or remove the brackets"),
                    );
                }
                return Some(params);
            }
            if self.parse_generic_param(&mut params).is_none() {
                return self.recover_generics(open, params, resume);
            }
        }
    }

    /// `T` or `T: A + B`, and the `,` after it. Adds the parameter to
    /// `params` as soon as its name is known.
    fn parse_generic_param(&mut self, params: &mut Vec<GenericParam>) -> Option<()> {
        let name = self.expect_ident("a type parameter")?;
        let bounds = vec![];
        params.push(GenericParam { name, bounds });
        let mut after = "`:`, `,` or `]` after the type parameter";
        if self.eat(&TokenKind::Colon) {
            loop {
                self.skip_newlines();
                let bound = self.expect_ident("a bound, such as `Copy`")?;
                params.last_mut()?.bounds.push(bound);
                if !self.eat(&TokenKind::Plus) {
                    break;
                }
            }
            after = "`+`, `,` or `]` after the bound";
        }
        self.skip_newlines();
        if !self.eat(&TokenKind::Comma) && !self.at(&TokenKind::RBracket) {
            self.error_expected(after);
            return None;
        }
        Some(())
    }

    /// After an error in the `[` at token index `open`: skips to the end of
    /// the brackets, and takes the names on the way for parameters.
    fn recover_generics(
        &mut self,
        open: usize,
        mut params: Vec<GenericParam>,
        resume: impl Fn(&Self) -> bool,
    ) -> Option<Vec<GenericParam>> {
        let close = self.closing_bracket(open);
        while Some(self.pos) != close {
            match *self.peek() {
                _ if close.is_none() && resume(self) => return Some(params),
                TokenKind::LBrace
                | TokenKind::RBrace
                | TokenKind::Fn
                | TokenKind::Type
                | TokenKind::Impl
                | TokenKind::Eof
                    if close.is_none() =>
                {
                    // The caller's recovery skips one token first. That must
                    // not be the start of the next item.
                    self.pos -= 1;
                    return None;
                }
                // Not a bound, which comes after `:` or `+`.
                TokenKind::Ident(sym)
                    if matches!(
                        self.tokens[self.pos - 1].kind,
                        TokenKind::LBracket
                            | TokenKind::Comma
                            | TokenKind::Newline
                            | TokenKind::Ident(_)
                    ) =>
                {
                    let span = self.peek_span();
                    params.push(GenericParam {
                        name: Ident { sym, span },
                        bounds: vec![],
                    });
                }
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => {
                    self.pos = self.closing_bracket(self.pos).unwrap_or(self.pos);
                }
                _ => {}
            }
            self.bump();
        }
        self.bump();
        Some(params)
    }

    /// `type Name struct { ... }`
    fn parse_type_decl(&mut self) -> Option<Item> {
        let start = self.expect(TokenKind::Type)?;
        let name = self.expect_ident("a type name")?;
        let generics =
            self.parse_generics(|p| matches!(p.peek(), TokenKind::Struct | TokenKind::Enum))?;
        match self.peek() {
            TokenKind::Struct => {
                self.bump();
                let (fields, end) = self.parse_field_decls()?;
                Some(Item::Struct(StructDecl {
                    name,
                    generics,
                    fields,
                    span: start.to(end),
                }))
            }
            TokenKind::Enum => {
                self.bump();
                let (variants, end) = self.parse_variant_decls()?;
                Some(Item::Enum(EnumDecl {
                    name,
                    generics,
                    variants,
                    span: start.to(end),
                }))
            }
            _ => {
                self.error_expected("`struct` or `enum`");
                None
            }
        }
    }

    /// `{ name: Type ... }`, one field per line or separated by commas.
    /// Returns the fields and the span of the closing `}`.
    fn parse_field_decls(&mut self) -> Option<(Vec<FieldDecl>, Span)> {
        self.expect(TokenKind::LBrace)?;
        let mut fields = vec![];
        loop {
            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Comma) {}
            if self.at(&TokenKind::RBrace) {
                break;
            }
            let name = self.expect_ident("a field name")?;
            self.expect(TokenKind::Colon)?;
            let ty = self.parse_type()?;
            fields.push(FieldDecl { name, ty });
            if !matches!(
                self.peek(),
                TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace
            ) {
                self.error_expected("a newline, `,` or `}` after the field");
                return None;
            }
        }
        let end = self.expect(TokenKind::RBrace)?;
        Some((fields, end))
    }

    /// `{ A, B(x: T, y: U) ... }`, one variant per line or separated by
    /// commas. Returns the variants and the span of the closing `}`.
    fn parse_variant_decls(&mut self) -> Option<(Vec<VariantDecl>, Span)> {
        self.expect(TokenKind::LBrace)?;
        let mut variants = vec![];
        loop {
            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Comma) {}
            if self.at(&TokenKind::RBrace) {
                break;
            }
            let name = self.expect_ident("a variant name")?;
            let mut fields = vec![];
            if self.eat(&TokenKind::LParen) {
                loop {
                    self.skip_newlines();
                    if self.at(&TokenKind::RParen) {
                        break;
                    }
                    let fname = self.expect_ident("a field name")?;
                    self.expect(TokenKind::Colon)?;
                    let ty = self.parse_type()?;
                    fields.push(FieldDecl { name: fname, ty });
                    self.skip_newlines();
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(TokenKind::RParen)?;
            }
            variants.push(VariantDecl { name, fields });
            if !matches!(
                self.peek(),
                TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace
            ) {
                self.error_expected("a newline, `,` or `}` after the variant");
                return None;
            }
        }
        let end = self.expect(TokenKind::RBrace)?;
        Some((variants, end))
    }

    /// `impl Name { fn ... }` or `impl[T] Name[T] { fn ... }`
    fn parse_impl(&mut self) -> Option<Item> {
        let start = self.expect(TokenKind::Impl)?;
        // `impl[T Name[T] {`: a name before `[` or `{` is the type.
        let generics = self.parse_generics(|p| {
            matches!(p.peek(), TokenKind::Ident(_))
                && matches!(p.peek_at(1), TokenKind::LBracket | TokenKind::LBrace)
        });
        let Some(generics) = generics else {
            // No type: skip the functions, which belong to nothing.
            if self.peek_at(1) == &TokenKind::LBrace {
                self.pos = self.matching_brace(self.pos + 1);
            }
            return None;
        };
        let ty = self.parse_impl_type(&generics)?;
        self.expect(TokenKind::LBrace)?;
        let close = self.matching_brace(self.pos - 1);
        let mut fns = vec![];
        loop {
            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Semi) {}
            match self.peek() {
                TokenKind::RBrace => break,
                TokenKind::Eof => break,
                TokenKind::Fn => match self.parse_fn() {
                    Some(f) => fns.push(f),
                    None => self.recover_in_impl(close),
                },
                _ => {
                    self.error_expected("`fn` or `}` in the `impl` block");
                    self.recover_in_impl(close);
                }
            }
        }
        let end = self.expect(TokenKind::RBrace)?;
        Some(Item::Impl(ImplDecl {
            generics,
            ty,
            fns,
            span: start.to(end),
        }))
    }

    /// `Name` or `Name[T]` after `impl`.
    fn parse_impl_type(&mut self, generics: &[GenericParam]) -> Option<TypeExpr> {
        let TokenKind::Ident(sym) = *self.peek() else {
            self.error_expected("a type name");
            return None;
        };
        let (start, span) = (self.pos, self.peek_span());
        if let Some(ty) = self.parse_type() {
            return Some(ty);
        }
        // An error in the brackets. Carry on with the only arguments that
        // are allowed here, the parameters of the `impl`.
        match self.closing_bracket(start + 1) {
            Some(close) => self.pos = close + 1,
            None => {
                while !matches!(
                    self.peek(),
                    TokenKind::LBrace
                        | TokenKind::Fn
                        | TokenKind::Type
                        | TokenKind::Impl
                        | TokenKind::Eof
                ) {
                    self.bump();
                }
                if !self.at(&TokenKind::LBrace) {
                    self.pos -= 1; // as in `recover_generics`
                    return None;
                }
            }
        }
        let args = generics
            .iter()
            .map(|p| TypeExpr {
                kind: TypeExprKind::Named(p.name.sym),
                span: p.name.span,
            })
            .collect();
        Some(TypeExpr {
            kind: TypeExprKind::Generic(Ident { sym, span }, args),
            span: span.to(self.prev_span()),
        })
    }

    /// `self`, `&self` or `&mut self` at the start of a parameter list.
    fn parse_receiver(&mut self) -> Option<Receiver> {
        let start = self.peek_span();
        let kind = match (self.peek_at(0), self.peek_at(1), self.peek_at(2)) {
            (TokenKind::SelfValue, _, _) => ReceiverKind::Value,
            (TokenKind::Amp, TokenKind::SelfValue, _) => ReceiverKind::Ref,
            (TokenKind::Amp, TokenKind::Ident(_), TokenKind::SelfValue)
                if self.is_mut(self.peek_at(1)) =>
            {
                ReceiverKind::RefMut
            }
            _ => return None,
        };
        while !self.at(&TokenKind::SelfValue) {
            self.bump();
        }
        let end = self.bump().span;
        Some(Receiver {
            kind,
            span: start.to(end),
        })
    }

    /// `mut` is not a keyword (it only appears in `&mut`), so it lexes as
    /// an identifier.
    fn is_mut(&self, tok: &TokenKind) -> bool {
        matches!(tok, TokenKind::Ident(sym) if *sym == self.mut_sym)
    }

    /// Consumes `mut` after `&`, if present.
    fn eat_mut(&mut self) -> bool {
        if self.is_mut(self.peek()) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn parse_fn(&mut self) -> Option<FnDecl> {
        let start = self.expect(TokenKind::Fn)?;
        let name = self.expect_ident("a function name")?;
        let generics = self.parse_generics(|p| p.at(&TokenKind::LParen))?;
        self.expect(TokenKind::LParen)?;
        self.skip_newlines();
        let receiver = self.parse_receiver();
        let mut params = vec![];
        if receiver.is_some() {
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) && !self.at(&TokenKind::RParen) {
                self.error_expected("`,` or `)` after the receiver");
                return None;
            }
        }
        loop {
            self.skip_newlines();
            if self.at(&TokenKind::RParen) {
                break;
            }
            let pname = self.expect_ident("a parameter name")?;
            self.expect(TokenKind::Colon)?;
            let ty = self.parse_type()?;
            params.push(Param { name: pname, ty });
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.skip_newlines();
        self.expect(TokenKind::RParen)?;
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        let span = start.to(body.span);
        Some(FnDecl {
            name,
            generics,
            receiver,
            params,
            ret,
            body,
            span,
        })
    }

    fn parse_type(&mut self) -> Option<TypeExpr> {
        match *self.peek() {
            // `&&T` is `& &T`: the lexer reads `&&` as one token.
            TokenKind::Amp | TokenKind::AndAnd => {
                let double = self.at(&TokenKind::AndAnd);
                let start = self.bump().span;
                let mutable = self.eat_mut();
                let inner = self.parse_type()?;
                let span = start.to(inner.span);
                let ty = TypeExpr {
                    kind: TypeExprKind::Ref(mutable, Box::new(inner)),
                    span: if double { second_amp(span) } else { span },
                };
                Some(if double {
                    TypeExpr {
                        kind: TypeExprKind::Ref(false, Box::new(ty)),
                        span,
                    }
                } else {
                    ty
                })
            }
            TokenKind::SelfType => {
                let span = self.bump().span;
                Some(TypeExpr {
                    kind: TypeExprKind::Named(self.self_type),
                    span,
                })
            }
            TokenKind::Ident(sym) => {
                let span = self.bump().span;
                if !self.at(&TokenKind::LBracket) {
                    return Some(TypeExpr {
                        kind: TypeExprKind::Named(sym),
                        span,
                    });
                }
                let (args, end) = self.parse_type_args()?;
                Some(TypeExpr {
                    kind: TypeExprKind::Generic(Ident { sym, span }, args),
                    span: span.to(end),
                })
            }
            TokenKind::LParen => {
                let start = self.peek_span();
                let (elems, trailing_comma, end) = self.parse_parenthesized(Self::parse_type)?;
                let kind = match elems.len() {
                    0 => TypeExprKind::Unit,
                    1 if !trailing_comma => return elems.into_iter().next(),
                    _ => TypeExprKind::Tuple(elems),
                };
                Some(TypeExpr {
                    kind,
                    span: start.to(end),
                })
            }
            _ => {
                self.error_expected("a type");
                None
            }
        }
    }

    /// `[A, B]` after a type name. Returns the types and the span of the
    /// closing `]`.
    fn parse_type_args(&mut self) -> Option<(Vec<TypeExpr>, Span)> {
        self.expect(TokenKind::LBracket)?;
        let mut args = vec![];
        loop {
            self.skip_newlines();
            if self.at(&TokenKind::RBracket) {
                break;
            }
            args.push(self.parse_type()?);
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.skip_newlines();
        let end = self.expect(TokenKind::RBracket)?;
        Some((args, end))
    }

    // ----- blocks and statements -----------------------------------------

    fn parse_block(&mut self) -> Option<Block> {
        self.with_struct_lits(true, Self::parse_block_inner)
    }

    fn parse_block_inner(&mut self) -> Option<Block> {
        let start = self.expect(TokenKind::LBrace)?;
        let mut stmts = vec![];
        let mut tail = None;
        loop {
            while self.eat(&TokenKind::Newline) || self.eat(&TokenKind::Semi) {}
            if matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            if matches!(self.peek(), TokenKind::Let | TokenKind::Var) {
                match self.parse_let() {
                    Some(stmt) => stmts.push(stmt),
                    None => self.recover_stmt(),
                }
                continue;
            }
            let Some(expr) = self.parse_expr() else {
                self.recover_stmt();
                continue;
            };
            match self.peek() {
                TokenKind::Semi => {
                    self.bump();
                    stmts.push(Stmt::Expr(expr));
                }
                TokenKind::RBrace => {
                    tail = Some(expr);
                    break;
                }
                TokenKind::Newline => {
                    self.skip_newlines();
                    if self.at(&TokenKind::RBrace) {
                        tail = Some(expr);
                        break;
                    }
                    stmts.push(Stmt::Expr(expr));
                }
                TokenKind::Eof => stmts.push(Stmt::Expr(expr)),
                _ => {
                    self.error_expected("a newline or `;` after the expression");
                    stmts.push(Stmt::Expr(expr));
                    self.recover_stmt();
                }
            }
        }
        let end = self.expect(TokenKind::RBrace)?;
        Some(Block {
            stmts,
            tail,
            span: start.to(end),
        })
    }

    fn parse_let(&mut self) -> Option<Stmt> {
        let kw = self.bump();
        let mutable = kw.kind == TokenKind::Var;
        let pat = self.parse_pattern()?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq)?;
        let init = self.parse_expr()?;
        match self.peek() {
            TokenKind::Newline | TokenKind::Semi => {
                self.bump();
            }
            TokenKind::RBrace | TokenKind::Eof => {}
            _ => {
                self.error_expected("a newline or `;` after the `let` statement");
                return None;
            }
        }
        let span = kw.span.to(self.span_of(init));
        Some(Stmt::Let {
            pat,
            mutable,
            ty,
            init,
            span,
        })
    }

    // ----- patterns ------------------------------------------------------

    /// `( item, ... )` with newlines allowed inside and an optional trailing
    /// comma. Returns the items, whether a trailing comma was present, and
    /// the span of the closing `)`.
    fn parse_parenthesized<T>(
        &mut self,
        item: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<(Vec<T>, bool, Span)> {
        self.with_struct_lits(true, |p| p.parse_parenthesized_inner(item))
    }

    fn parse_parenthesized_inner<T>(
        &mut self,
        item: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<(Vec<T>, bool, Span)> {
        self.parse_delimited(TokenKind::LParen, TokenKind::RParen, item)
    }

    /// `open item, item, ... close`, allowing line breaks and a trailing
    /// comma. Returns the items, whether a trailing comma was present, and
    /// the span of `close`.
    fn parse_delimited<T>(
        &mut self,
        open: TokenKind,
        close: TokenKind,
        mut item: impl FnMut(&mut Self) -> Option<T>,
    ) -> Option<(Vec<T>, bool, Span)> {
        self.expect(open)?;
        let mut items = vec![];
        let mut trailing_comma = false;
        loop {
            self.skip_newlines();
            if self.at(&close) {
                break;
            }
            items.push(item(self)?);
            self.skip_newlines();
            trailing_comma = self.eat(&TokenKind::Comma);
            if !trailing_comma {
                break;
            }
        }
        self.skip_newlines();
        let end = self.expect(close)?;
        Some((items, trailing_comma, end))
    }

    /// A pattern, including `p | q` alternatives.
    fn parse_pattern(&mut self) -> Option<PatId> {
        let first = self.parse_pattern_alt()?;
        if !self.at(&TokenKind::Pipe) {
            return Some(first);
        }
        let mut alts = vec![first];
        while self.eat(&TokenKind::Pipe) {
            self.skip_newlines();
            alts.push(self.parse_pattern_alt()?);
        }
        let span = self
            .module
            .pat(first)
            .span
            .to(self.module.pat(*alts.last().unwrap()).span);
        Some(self.module.alloc_pat(PatKind::Or(alts), span))
    }

    /// One alternative of a pattern (no top-level `|`).
    fn parse_pattern_alt(&mut self) -> Option<PatId> {
        let span = self.peek_span();
        match *self.peek() {
            TokenKind::LParen => {
                let (elems, trailing_comma, end) = self.parse_parenthesized(Self::parse_pattern)?;
                if elems.len() == 1 && !trailing_comma {
                    return elems.into_iter().next();
                }
                Some(self.module.alloc_pat(PatKind::Tuple(elems), span.to(end)))
            }
            TokenKind::Ident(_) | TokenKind::SelfType => self.parse_named_pattern(),
            TokenKind::Int(_)
            | TokenKind::Minus
            | TokenKind::Char(_)
            | TokenKind::True
            | TokenKind::False => {
                let lo = self.parse_pat_lit()?;
                if !self.eat(&TokenKind::DotDotEq) {
                    let span = span.to(self.prev_span());
                    return Some(self.module.alloc_pat(PatKind::Lit(lo), span));
                }
                let hi = self.parse_pat_lit()?;
                let span = span.to(self.prev_span());
                Some(self.module.alloc_pat(PatKind::Range(lo, hi), span))
            }
            _ => {
                self.error_expected("a pattern");
                None
            }
        }
    }

    /// `-1`, `'a'`, `true` in a pattern.
    fn parse_pat_lit(&mut self) -> Option<PatLit> {
        let negative = self.eat(&TokenKind::Minus);
        let lit = match *self.peek() {
            TokenKind::Int(v) => PatLit::Int(if negative { -(v as i128) } else { v as i128 }),
            TokenKind::Char(c) if !negative => PatLit::Char(c),
            TokenKind::True if !negative => PatLit::Bool(true),
            TokenKind::False if !negative => PatLit::Bool(false),
            _ => {
                let what = if negative {
                    "an integer literal"
                } else {
                    "an integer, character or `bool` literal"
                };
                self.error_expected(what);
                return None;
            }
        };
        self.bump();
        Some(lit)
    }

    /// Patterns that start with a name: `_`, `x`, `V(..)`, `E.V`, `E.V(..)`
    /// and `S { .. }`.
    fn parse_named_pattern(&mut self) -> Option<PatId> {
        let first = self.pattern_name()?;
        if first.sym == self.underscore {
            return Some(self.module.alloc_pat(PatKind::Wild, first.span));
        }
        match self.peek() {
            TokenKind::LParen => {
                let (args, _, end) = self.parse_parenthesized(Self::parse_pattern)?;
                let kind = PatKind::Variant {
                    enum_name: None,
                    name: first,
                    args: Some(args),
                };
                Some(self.module.alloc_pat(kind, first.span.to(end)))
            }
            TokenKind::Dot => {
                self.bump();
                let name = self.expect_ident("a variant name")?;
                let (args, end) = if self.at(&TokenKind::LParen) {
                    let (args, _, end) = self.parse_parenthesized(Self::parse_pattern)?;
                    (Some(args), end)
                } else {
                    (None, name.span)
                };
                let kind = PatKind::Variant {
                    enum_name: Some(first),
                    name,
                    args,
                };
                Some(self.module.alloc_pat(kind, first.span.to(end)))
            }
            TokenKind::LBrace => self.parse_struct_pattern(first),
            // `Self` is a type, so on its own it can't name a variable.
            // As a binding it would silently match everything.
            _ if first.sym == self.self_type => {
                self.diags.push(
                    Diagnostic::error("E0101", "expected a pattern, found `Self`")
                        .primary(first.span, "")
                        .hint(
                            "name a variant, `Self.Variant`, or take a struct apart, `Self { .. }`",
                        ),
                );
                Some(self.module.alloc_pat(PatKind::Wild, first.span))
            }
            _ => Some(self.module.alloc_pat(PatKind::Binding(first), first.span)),
        }
    }

    /// An identifier, or `Self` as a type name, at the start of a pattern.
    fn pattern_name(&mut self) -> Option<Ident> {
        if self.at(&TokenKind::SelfType) {
            let span = self.bump().span;
            return Some(Ident {
                sym: self.self_type,
                span,
            });
        }
        self.expect_ident("a pattern")
    }

    /// `Name { f: p, g, .. }` after `Name`.
    fn parse_struct_pattern(&mut self, name: Ident) -> Option<PatId> {
        self.expect(TokenKind::LBrace)?;
        let mut fields = vec![];
        let mut rest = false;
        loop {
            self.skip_newlines();
            if self.at(&TokenKind::RBrace) {
                break;
            }
            if self.eat(&TokenKind::DotDot) {
                rest = true;
                self.skip_newlines();
                break;
            }
            let field = self.expect_ident("a field name")?;
            let pat = if self.eat(&TokenKind::Colon) {
                self.parse_pattern()?
            } else {
                self.module.alloc_pat(PatKind::Binding(field), field.span)
            };
            fields.push(FieldPat { name: field, pat });
            self.skip_newlines();
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let end = self.expect(TokenKind::RBrace)?;
        let kind = PatKind::Struct { name, fields, rest };
        Some(self.module.alloc_pat(kind, name.span.to(end)))
    }

    /// `match scrutinee { pat [if guard] => body ... }`; arms are separated
    /// by newlines or commas.
    fn parse_match(&mut self) -> Option<ExprId> {
        let start = self.bump().span; // match
        let scrut = self.parse_cond()?;
        self.expect(TokenKind::LBrace)?;
        let arms = self.with_struct_lits(true, |p| {
            let mut arms = vec![];
            loop {
                while p.eat(&TokenKind::Newline) || p.eat(&TokenKind::Comma) {}
                if p.at(&TokenKind::RBrace) {
                    break;
                }
                let arm_start = p.peek_span();
                let Some(arm) = p.parse_arm() else {
                    if p.at(&TokenKind::Eof) {
                        break;
                    }
                    // Skip to the next arm and keep a placeholder for this
                    // one: its `Error` body tells the type checker the
                    // arms are incomplete, so it doesn't report missing
                    // cases.
                    p.recover_arm();
                    let span = arm_start.to(p.prev_span());
                    let pat = p.module.alloc_pat(PatKind::Wild, span);
                    let body = p.alloc(ExprKind::Error, span);
                    arms.push(Arm {
                        pat,
                        guard: None,
                        body,
                    });
                    continue;
                };
                arms.push(arm);
                if !matches!(
                    p.peek(),
                    TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace
                ) {
                    // Report it and carry on with the next arm.
                    p.error_expected("a newline, `,` or `}` after the match arm");
                }
            }
            Some(arms)
        })?;
        let end = self.expect(TokenKind::RBrace)?;
        Some(self.alloc(ExprKind::Match(scrut, arms), start.to(end)))
    }

    /// `pat [if guard] => body`
    fn parse_arm(&mut self) -> Option<Arm> {
        let pat = self.parse_pattern()?;
        let guard = if self.eat(&TokenKind::If) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        self.expect(TokenKind::FatArrow)?;
        self.skip_newlines();
        let body = self.parse_expr()?;
        Some(Arm { pat, guard, body })
    }

    /// Skips the rest of a match arm: up to a newline or `,` at nesting
    /// depth 0, or the `}` that closes the `match` (none consumed).
    fn recover_arm(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                TokenKind::Eof => return,
                TokenKind::Newline | TokenKind::Comma | TokenKind::RBrace if depth == 0 => {
                    return;
                }
                TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// `let pat = scrutinee` after `if` or `while`.
    fn parse_let_cond(&mut self) -> Option<(PatId, ExprId)> {
        self.expect(TokenKind::Let)?;
        let pat = self.parse_pattern()?;
        self.expect(TokenKind::Eq)?;
        let scrut = self.parse_cond()?;
        Some((pat, scrut))
    }

    // ----- expressions ---------------------------------------------------

    fn parse_expr(&mut self) -> Option<ExprId> {
        let lhs = self.parse_binary(1)?;
        if matches!(self.peek(), TokenKind::DotDot | TokenKind::DotDotEq) {
            self.range_error();
            return None;
        }
        let op = match self.peek() {
            TokenKind::Eq => None,
            TokenKind::PlusEq => Some(BinOp::Add),
            TokenKind::MinusEq => Some(BinOp::Sub),
            TokenKind::StarEq => Some(BinOp::Mul),
            TokenKind::SlashEq => Some(BinOp::Div),
            TokenKind::PercentEq => Some(BinOp::Rem),
            _ => return Some(lhs),
        };
        self.bump();
        let rhs = self.parse_expr()?;
        let span = self.span_of(lhs).to(self.span_of(rhs));
        let kind = if self.is_error(lhs) {
            ExprKind::Error // `v[] = 1`
        } else {
            ExprKind::Assign(op, lhs, rhs)
        };
        Some(self.alloc(kind, span))
    }

    fn binop(kind: &TokenKind) -> Option<(BinOp, u8)> {
        use TokenKind as T;
        Some(match kind {
            T::OrOr => (BinOp::Or, 1),
            T::AndAnd => (BinOp::And, 2),
            T::EqEq => (BinOp::Eq, 3),
            T::Ne => (BinOp::Ne, 3),
            T::Lt => (BinOp::Lt, 3),
            T::Le => (BinOp::Le, 3),
            T::Gt => (BinOp::Gt, 3),
            T::Ge => (BinOp::Ge, 3),
            T::Pipe => (BinOp::BitOr, 4),
            T::Caret => (BinOp::BitXor, 5),
            T::Amp => (BinOp::BitAnd, 6),
            T::Shl => (BinOp::Shl, 7),
            T::Shr => (BinOp::Shr, 7),
            T::Plus => (BinOp::Add, 8),
            T::Minus => (BinOp::Sub, 8),
            T::Star => (BinOp::Mul, 9),
            T::Slash => (BinOp::Div, 9),
            T::Percent => (BinOp::Rem, 9),
            _ => return None,
        })
    }

    fn parse_binary(&mut self, min_prec: u8) -> Option<ExprId> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, prec)) = Self::binop(self.peek()) {
            if prec < min_prec {
                break;
            }
            self.bump();
            let rhs = self.parse_binary(prec + 1)?;
            let span = self.span_of(lhs).to(self.span_of(rhs));
            lhs = self.alloc(ExprKind::Binary(op, lhs, rhs), span);
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<ExprId> {
        let op = match self.peek() {
            TokenKind::Minus => UnOp::Neg,
            TokenKind::Not => UnOp::Not,
            TokenKind::Star => {
                let start = self.bump().span;
                let operand = self.parse_unary()?;
                let span = start.to(self.span_of(operand));
                return Some(self.alloc(ExprKind::Deref(operand), span));
            }
            TokenKind::Amp | TokenKind::AndAnd => return self.parse_ref(),
            _ => return self.parse_postfix(),
        };
        let start = self.bump().span;
        let operand = self.parse_unary()?;
        let span = start.to(self.span_of(operand));
        Some(self.alloc(ExprKind::Unary(op, operand), span))
    }

    /// `&e` or `&mut e`; `&&e` is `& &e` (the lexer reads `&&` as one
    /// token).
    fn parse_ref(&mut self) -> Option<ExprId> {
        let double = self.at(&TokenKind::AndAnd);
        let start = self.bump().span;
        let mutable = self.eat_mut();
        let operand = self.parse_unary()?;
        let span = start.to(self.span_of(operand));
        let inner_span = if double { second_amp(span) } else { span };
        let inner = self.alloc(ExprKind::Ref(mutable, operand), inner_span);
        Some(if double {
            self.alloc(ExprKind::Ref(false, inner), span)
        } else {
            inner
        })
    }

    fn parse_postfix(&mut self) -> Option<ExprId> {
        let mut expr = self.parse_primary()?;
        // After an error in the brackets of `f[..](x)`, all of it is an
        // `Error`, so that the type checker reports nothing about it.
        let mut broken = self.is_error(expr);
        loop {
            match self.peek() {
                TokenKind::LParen => {
                    let (args, end) = self.parse_args()?;
                    let span = self.span_of(expr).to(end);
                    expr = self.alloc(ExprKind::Call(expr, args), span);
                }
                TokenKind::Dot => {
                    self.bump();
                    if let TokenKind::Int(index) = *self.peek() {
                        let index_span = self.bump().span;
                        let span = self.span_of(expr).to(index_span);
                        let index = u32::try_from(index).unwrap_or(u32::MAX);
                        expr = self.alloc(ExprKind::TupleField(expr, index, index_span), span);
                        continue;
                    }
                    let name = self.expect_ident("a field or method name")?;
                    if self.at(&TokenKind::LParen) {
                        let (args, end) = self.parse_args()?;
                        let span = self.span_of(expr).to(end);
                        expr = self.alloc(ExprKind::MethodCall(expr, name, args), span);
                    } else {
                        let span = self.span_of(expr).to(name.span);
                        expr = self.alloc(ExprKind::Field(expr, name), span);
                    }
                }
                TokenKind::Question => {
                    let end = self.bump().span;
                    let span = self.span_of(expr).to(end);
                    expr = self.alloc(ExprKind::Try(expr), span);
                }
                TokenKind::LBracket => {
                    let after_name = matches!(self.module.expr(expr).kind,
                        ExprKind::Name(sym) if sym != self.self_value);
                    expr = self.parse_brackets(expr)?;
                    // `Name[..] {` starts a struct literal where `Name {` does.
                    if after_name && !self.no_struct_lit && self.at(&TokenKind::LBrace) {
                        let open = self.pos;
                        broken |= self.is_error(expr);
                        expr = match self.parse_struct_lit(expr) {
                            Some(lit) => lit,
                            None => self.skip_brackets(expr, open)?,
                        };
                    }
                    broken |= self.is_error(expr);
                }
                _ if broken => {
                    let span = self.span_of(expr);
                    return Some(self.alloc(ExprKind::Error, span));
                }
                _ => return Some(expr),
            }
        }
    }

    fn is_error(&self, e: ExprId) -> bool {
        matches!(self.module.expr(e).kind, ExprKind::Error)
    }

    /// `[index]` or `[type, ...]` after `base`. An `Error` if something in
    /// the brackets is wrong but their end is clear.
    fn parse_brackets(&mut self, base: ExprId) -> Option<ExprId> {
        let open = self.pos;
        let items = self.with_struct_lits(true, |p| {
            p.parse_delimited(TokenKind::LBracket, TokenKind::RBracket, Self::parse_expr)
        });
        let Some((items, trailing_comma, end)) = items else {
            return self.skip_brackets(base, open);
        };
        let kind = match items[..] {
            [] => {
                let span = self.tokens[open].span.to(end);
                self.diags.push(
                    Diagnostic::error("E0101", "empty brackets")
                        .primary(span, "expected an index or a type argument"),
                );
                ExprKind::Error
            }
            // `f[g[]]`
            _ if items.iter().any(|&e| self.is_error(e)) => ExprKind::Error,
            [index] if !trailing_comma => ExprKind::Index(base, index),
            _ => ExprKind::TypeArgs(base, items),
        };
        let span = self.span_of(base).to(end);
        Some(self.alloc(kind, span))
    }

    /// After an error in the bracket at token index `open`: skips to its
    /// end and makes an `Error` of it and the `base` before it. `None` if it
    /// isn't closed.
    fn skip_brackets(&mut self, base: ExprId, open: usize) -> Option<ExprId> {
        self.pos = self.closing_bracket(open)? + 1;
        let span = self.span_of(base).to(self.prev_span());
        Some(self.alloc(ExprKind::Error, span))
    }

    /// E0103 for the `..` or `..=` at the current token, outside the
    /// places a range may be: the target of a `for` loop (`a..b`) and a
    /// pattern (`a..=b`).
    fn range_error(&mut self) {
        let span = self.peek_span();
        let d = if self.at(&TokenKind::DotDot) {
            Diagnostic::error(
                "E0103",
                "a range `a..b` can only be the target of a `for` loop",
            )
            .primary(span, "ranges aren't values")
            .hint("loop over it with `for i in a..b { ... }`, or use a `while` loop")
        } else {
            Diagnostic::error("E0103", "an inclusive range `a..=b` can only be a pattern")
                .primary(span, "not allowed in an expression")
                .hint("a `for` loop takes a half-open range `a..b`, which stops before `b`")
        };
        self.diags.push(d);
    }

    /// E0103 for a `for` loop's range with no `which` (lower or upper)
    /// bound, at the `..`: `for i in ..n` or `for i in n..`.
    fn missing_bound(&mut self, which: &str, span: Span) {
        self.diags.push(
            Diagnostic::error("E0103", "a range in a `for` loop needs both bounds")
                .primary(span, format!("no {which} bound"))
                .hint("write both bounds, as in `for i in 0..n`; to loop without an end, use `loop` or `while`"),
        );
    }

    /// `for pat in target { body }`. The target is a range `lo..hi` or an
    /// expression, with no struct literals at its top level, as for the
    /// condition of `while`.
    fn parse_for(&mut self) -> Option<ExprId> {
        let start = self.bump().span; // for
        let pat = self.parse_pattern()?;
        self.expect(TokenKind::In)?;
        let target = self.with_struct_lits(false, |p| {
            if matches!(p.peek(), TokenKind::DotDot | TokenKind::DotDotEq) {
                p.missing_bound("lower", p.peek_span());
                return None;
            }
            let lo = p.parse_binary(1)?;
            match p.peek() {
                TokenKind::DotDot => {
                    let dots = p.bump().span;
                    if p.at(&TokenKind::LBrace) {
                        p.missing_bound("upper", dots);
                        return None;
                    }
                    let hi = p.parse_binary(1)?;
                    Some(ForTarget::Range(lo, hi))
                }
                TokenKind::DotDotEq => {
                    p.range_error();
                    None
                }
                _ => Some(ForTarget::Expr(lo)),
            }
        })?;
        let body = self.parse_block()?;
        let span = start.to(body.span);
        Some(self.alloc(ExprKind::For(pat, target, body), span))
    }

    /// Call arguments: `( expr, ... )`. Returns them and the span of `)`.
    fn parse_args(&mut self) -> Option<(Vec<ExprId>, Span)> {
        let (args, _, end) = self.parse_parenthesized(Self::parse_expr)?;
        Some((args, end))
    }

    fn parse_primary(&mut self) -> Option<ExprId> {
        let span = self.peek_span();
        let kind = match self.peek().clone() {
            TokenKind::Int(v) => ExprKind::Int(v),
            TokenKind::Float(v) => ExprKind::Float(v),
            TokenKind::Char(c) => ExprKind::Char(c),
            TokenKind::Str(s) => ExprKind::Str(s),
            TokenKind::True => ExprKind::Bool(true),
            TokenKind::False => ExprKind::Bool(false),
            TokenKind::Ident(sym)
                if sym == self.vec_sym && self.peek_at(1) == &TokenKind::LBracket =>
            {
                self.bump();
                let (elems, _, end) = self.with_struct_lits(true, |p| {
                    p.parse_delimited(TokenKind::LBracket, TokenKind::RBracket, Self::parse_expr)
                })?;
                return Some(self.alloc(ExprKind::VecLit(elems), span.to(end)));
            }
            TokenKind::Ident(sym) => ExprKind::Name(sym),
            TokenKind::SelfValue => ExprKind::Name(self.self_value),
            TokenKind::SelfType => ExprKind::Name(self.self_type),
            TokenKind::LParen => return self.parse_paren(),
            TokenKind::LBrace => {
                let block = self.parse_block()?;
                let span = block.span;
                return Some(self.alloc(ExprKind::Block(block), span));
            }
            TokenKind::If => return self.parse_if(),
            TokenKind::Match => return self.parse_match(),
            TokenKind::While if self.peek_at(1) == &TokenKind::Let => {
                self.bump();
                let (pat, scrut) = self.parse_let_cond()?;
                let body = self.parse_block()?;
                let span = span.to(body.span);
                return Some(self.alloc(ExprKind::WhileLet(pat, scrut, body), span));
            }
            TokenKind::While => {
                self.bump();
                let cond = self.parse_cond()?;
                let body = self.parse_block()?;
                let span = span.to(body.span);
                return Some(self.alloc(ExprKind::While(cond, body), span));
            }
            TokenKind::For => return self.parse_for(),
            TokenKind::Loop => {
                self.bump();
                let body = self.parse_block()?;
                let span = span.to(body.span);
                return Some(self.alloc(ExprKind::Loop(body), span));
            }
            TokenKind::Break => {
                self.bump();
                let value = self.parse_optional_value()?;
                let span = value.map(|v| span.to(self.span_of(v))).unwrap_or(span);
                return Some(self.alloc(ExprKind::Break(value), span));
            }
            TokenKind::Return => {
                self.bump();
                let value = self.parse_optional_value()?;
                let span = value.map(|v| span.to(self.span_of(v))).unwrap_or(span);
                return Some(self.alloc(ExprKind::Return(value), span));
            }
            TokenKind::Continue => ExprKind::Continue,
            _ => {
                let found = self.peek().describe();
                self.diags.push(
                    Diagnostic::error("E0102", format!("expected an expression, found {found}"))
                        .primary(span, ""),
                );
                return None;
            }
        };
        let is_name = matches!(self.bump().kind, TokenKind::Ident(_) | TokenKind::SelfType);
        let expr = self.alloc(kind, span);
        if is_name && !self.no_struct_lit && self.at(&TokenKind::LBrace) {
            return self.parse_struct_lit(expr);
        }
        Some(expr)
    }

    /// The optional operand of `break` / `return`. Returns `Some(None)` when
    /// there is no operand and `None` on a parse error.
    fn parse_optional_value(&mut self) -> Option<Option<ExprId>> {
        let ends = matches!(
            self.peek(),
            TokenKind::Newline
                | TokenKind::Semi
                | TokenKind::RBrace
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::Comma
                | TokenKind::Eof
        );
        if ends {
            Some(None)
        } else {
            self.parse_expr().map(Some)
        }
    }

    /// `()`, `(e)` (grouping), or a tuple `(a, b)` / `(a,)`.
    fn parse_paren(&mut self) -> Option<ExprId> {
        let start = self.peek_span();
        let (elems, trailing_comma, end) = self.parse_parenthesized(Self::parse_expr)?;
        let span = start.to(end);
        match elems.len() {
            0 => Some(self.alloc(ExprKind::Unit, span)),
            1 if !trailing_comma => Some(elems[0]),
            _ => Some(self.alloc(ExprKind::Tuple(elems), span)),
        }
    }

    /// The condition of `if`/`while`: no struct literals at the top level.
    fn parse_cond(&mut self) -> Option<ExprId> {
        self.with_struct_lits(false, Self::parse_expr)
    }

    /// `{ field: value, shorthand, ... }` after `Name` or `Name[..]`.
    fn parse_struct_lit(&mut self, name: ExprId) -> Option<ExprId> {
        self.expect(TokenKind::LBrace)?;
        let mut fields = vec![];
        let end = self.with_struct_lits(true, |p| {
            loop {
                while p.eat(&TokenKind::Newline) {}
                if p.at(&TokenKind::RBrace) {
                    break;
                }
                let field = p.expect_ident("a field name")?;
                let value = if p.eat(&TokenKind::Colon) {
                    p.parse_expr()?
                } else {
                    p.alloc(ExprKind::Name(field.sym), field.span)
                };
                fields.push(FieldInit { name: field, value });
                while p.eat(&TokenKind::Newline) {}
                if !p.eat(&TokenKind::Comma) {
                    break;
                }
            }
            while p.eat(&TokenKind::Newline) {}
            p.expect(TokenKind::RBrace)
        })?;
        let span = self.span_of(name).to(end);
        Some(self.alloc(ExprKind::StructLit(name, fields), span))
    }

    fn parse_if(&mut self) -> Option<ExprId> {
        let start = self.bump().span; // if
        // `Ok(cond)` for `if cond`, `Err((pat, scrutinee))` for `if let`.
        let head = if self.at(&TokenKind::Let) {
            Err(self.parse_let_cond()?)
        } else {
            Ok(self.parse_cond()?)
        };
        let then = self.parse_block()?;
        let mut end = then.span;
        // Allow `else` on the line after the closing `}`.
        let save = self.pos;
        self.skip_newlines();
        let els = if self.eat(&TokenKind::Else) {
            let e = if self.at(&TokenKind::If) {
                self.parse_if()?
            } else {
                let block = self.parse_block()?;
                let span = block.span;
                self.alloc(ExprKind::Block(block), span)
            };
            end = self.span_of(e);
            Some(e)
        } else {
            self.pos = save;
            None
        };
        let kind = match head {
            Ok(cond) => ExprKind::If(cond, then, els),
            Err((pat, scrut)) => ExprKind::IfLet(pat, scrut, then, els),
        };
        Some(self.alloc(kind, start.to(end)))
    }
}

/// For `&&x` (or `&&T`), which starts with one `&&` token: the span of
/// the inner `&x`, which starts at the second `&`.
fn second_amp(span: Span) -> Span {
    Span::new(span.lo + 1, span.hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dump::dump_module;

    /// Parses `src`, returning the S-expression dump and the error codes.
    fn parse_str(src: &str) -> (String, Vec<&'static str>) {
        let file = SourceFile::new("test.fe", src);
        let mut interner = Interner::new();
        let mut diags = Diagnostics::new();
        let module = parse(&file, &mut interner, &mut diags);
        (
            dump_module(&module, &interner),
            diags.iter().map(|d| d.code).collect(),
        )
    }

    fn ok(src: &str) -> String {
        let (dump, codes) = parse_str(src);
        assert!(codes.is_empty(), "unexpected errors {codes:?} in:\n{src}");
        dump
    }

    /// Parses `body` as the body of `fn f()` and returns the block dump.
    fn body(body: &str) -> String {
        let dump = ok(&format!("fn f() {{\n{body}\n}}"));
        dump.strip_prefix("(fn f () ")
            .unwrap()
            .strip_suffix(')')
            .unwrap()
            .to_string()
    }

    #[test]
    fn precedence_and_associativity() {
        assert_eq!(body("1 + 2 * 3"), "(block => (+ 1 (* 2 3)))");
        assert_eq!(body("1 - 2 - 3"), "(block => (- (- 1 2) 3))");
        assert_eq!(
            body("a || b && c == d"),
            "(block => (|| a (&& b (== c d))))"
        );
        assert_eq!(body("-a * !b"), "(block => (* (- a) (! b)))");
        assert_eq!(
            body("1 | 2 ^ 3 & 4 << 5"),
            "(block => (| 1 (^ 2 (& 3 (<< 4 5)))))"
        );
        assert_eq!(body("(1 + 2) * 3"), "(block => (* (+ 1 2) 3))");
        assert_eq!(body("(1, (2, 3))"), "(block => (tuple 1 (tuple 2 3)))");
        assert_eq!(body("(1,)"), "(block => (tuple 1))");
        assert_eq!(body("t.0.1 + t.2"), "(block => (+ (.1 (.0 t)) (.2 t)))");
    }

    #[test]
    fn assignment_and_calls() {
        assert_eq!(body("x = y = 1"), "(block => (= x (= y 1)))");
        assert_eq!(
            body("x += f(1, g(2))"),
            "(block => (+= x (call f 1 (call g 2))))"
        );
        assert_eq!(body("f(\n  1,\n  2,\n)"), "(block => (call f 1 2))");
        assert_eq!(body("f()"), "(block => (call f))");
        assert_eq!(body("x.as_u8()"), "(block => (method x as_u8))");
        assert_eq!(
            body("f(x).a.b(1, 2)"),
            "(block => (method (. (call f x) a) b 1 2))"
        );
        assert_eq!(body("x\n  .as_f64()"), "(block => (method x as_f64))");
    }

    #[test]
    fn statements_and_tails() {
        assert_eq!(
            body("let x = 1\nvar y: int = 2\nx + y"),
            "(block (let x 1) (var y: int 2) => (+ x y))"
        );
        assert_eq!(body("f(); g();"), "(block (call f); (call g);)");
        assert_eq!(body("f()\ng()"), "(block (call f); => (call g))");
        assert_eq!(body("return\n"), "(block => (return))");
        assert_eq!(body("()"), "(block => ())");
        assert_eq!(body("let _ = f()"), "(block (let _ (call f)))");
        assert_eq!(
            body("let (a, (b, _)) = t"),
            "(block (let (tuple a (tuple b _)) t))"
        );
        assert_eq!(body("let (a,) = t"), "(block (let (tuple a) t))");
    }

    #[test]
    fn control_flow() {
        assert_eq!(
            body("if a { 1 } else if b { 2 } else { 3 }"),
            "(block => (if a (block => 1) (if b (block => 2) (block => 3))))"
        );
        assert_eq!(
            body("if a {\n  f()\n}\nelse {\n  g()\n}"),
            "(block => (if a (block => (call f)) (block => (call g))))"
        );
        assert_eq!(
            body("while i < 10 { i += 1 }"),
            "(block => (while (< i 10) (block => (+= i 1))))"
        );
        assert_eq!(
            body("loop { break 5 }"),
            "(block => (loop (block => (break 5))))"
        );
        assert_eq!(
            body("loop { continue }"),
            "(block => (loop (block => (continue))))"
        );
    }

    #[test]
    fn for_loops() {
        assert_eq!(
            body("for i in 0..n + 1 { f(i) }"),
            "(block => (for i (.. 0 (+ n 1)) (block => (call f i))))"
        );
        assert_eq!(
            body("for x in &mut v {\n  *x += 1\n}"),
            "(block => (for x (&mut v) (block => (+= (* x) 1))))"
        );
        assert_eq!(
            body("for (a, _) in &s.chars() {}"),
            "(block => (for (tuple a _) (& (method s chars)) (block)))"
        );
        // The target has no struct literals at its top level.
        assert_eq!(
            body("for p in &ps { p }"),
            "(block => (for p (& ps) (block => p)))"
        );
        // A range is only a `for` target; `..=` only a pattern.
        assert_eq!(parse_str("fn f() { let r = 0..10 }").1, vec!["E0103"]);
        assert_eq!(parse_str("fn f() { g(1..2) }").1, vec!["E0103"]);
        assert_eq!(parse_str("fn f() { for i in 0..=9 {} }").1, vec!["E0103"]);
        assert_eq!(parse_str("fn f() { for i in 0.. {} }").1, vec!["E0103"]);
        assert_eq!(parse_str("fn f() { for i in ..9 {} }").1, vec!["E0103"]);
        assert_eq!(parse_str("fn f() { for i 0..9 {} }").1, vec!["E0101"]);
    }

    #[test]
    fn functions() {
        assert_eq!(
            ok("fn add(a: int, b: int) -> int {\n  a + b\n}\n\nfn main() {}"),
            "(fn add (a: int b: int) -> int (block => (+ a b)))\n(fn main () (block))"
        );
        assert_eq!(
            ok("fn f(\n  a: int,\n) -> () { }"),
            "(fn f (a: int) -> () (block))"
        );
        assert_eq!(
            ok("fn f(p: (int, (bool, u8)), q: (int,), r: (int)) {}"),
            "(fn f (p: (int, (bool, u8)) q: (int,) r: int) (block))"
        );
    }

    #[test]
    fn patterns() {
        assert_eq!(
            body("let (a, _, Point { x, y: 0, .. }) = t"),
            "(block (let (tuple a _ (struct Point (x x) (y 0) ..)) t))"
        );
        assert_eq!(
            body(
                "match s {\n  Circle(r) => r\n  Shape.Rect(w, _) if w > 0.0 => w,\n  Shape.Empty | Other => 0.0\n}"
            ),
            "(block => (match s ((Circle r) => r) ((Shape.Rect w _) if (> w 0.0) => w) ((| Shape.Empty Other) => 0.0)))"
        );
        assert_eq!(
            body("match n { -5..=-1 => 1, 0 => 2, 'a'..='z' | true => 3, _ => {\n 4\n } }"),
            "(block => (match n (-5..=-1 => 1) (0 => 2) ((| 'a'..='z' true) => 3) (_ => (block => 4))))"
        );
        // The scrutinee can't be a struct literal; `{` starts the arms.
        assert_eq!(
            body("match p { Point { x, .. } => x }"),
            "(block => (match p ((struct Point (x x) ..) => x)))"
        );
        assert_eq!(
            body("if let Some(x) = o { x } else if let None = o { 0 } else { 1 }"),
            "(block => (if-let (Some x) o (block => x) (if-let None o (block => 0) (block => 1))))"
        );
        assert_eq!(
            body("while let Cons(h, _) = l { }"),
            "(block => (while-let (Cons h _) l (block)))"
        );
        let (_, codes) = parse_str("fn f() { match x { 1.5 => 0 } }");
        assert_eq!(codes, vec!["E0101"]);
        let (_, codes) = parse_str("fn f() { match x { 1 => 0 2 => 1 } }");
        assert_eq!(codes, vec!["E0101"]);
    }

    #[test]
    fn references() {
        assert_eq!(
            ok("fn f(a: &int, b: &mut P, c: &&mut (int, bool)) {}"),
            "(fn f (a: &int b: &mut P c: &&mut (int, bool)) (block))"
        );
        assert_eq!(
            body("swap(&mut a, &b.x)"),
            "(block => (call swap (&mut a) (& (. b x))))"
        );
        // Prefix operators bind tighter than binary ones and looser than
        // postfix ones.
        assert_eq!(body("*r + *s.x"), "(block => (+ (* r) (* (. s x))))");
        assert_eq!(body("-*r * 2"), "(block => (* (- (* r)) 2))");
        assert_eq!(body("*r = 1"), "(block => (= (* r) 1))");
        assert_eq!(body("**r += 1"), "(block => (+= (* (* r)) 1))");
        assert_eq!(body("&&x"), "(block => (& (& x)))");
        assert_eq!(body("&&mut x"), "(block => (& (&mut x)))");
        assert_eq!(body("a & &b"), "(block => (& a (& b)))");
        assert_eq!(
            body("match &mut x { _ => 1 }"),
            "(block => (match (&mut x) (_ => 1)))"
        );
        // A `*` at the start of a line starts a new statement.
        assert_eq!(body("f()\n*r = 2"), "(block (call f); => (= (* r) 2))");
    }

    #[test]
    fn question_mark() {
        // `?` is postfix: it binds as tightly as calls and `.`, and tighter
        // than prefix operators.
        assert_eq!(body("f()?"), "(block => (? (call f)))");
        assert_eq!(
            body("a.b()?.c?.d(1)?"),
            "(block => (? (method (? (. (? (method a b)) c)) d 1)))"
        );
        assert_eq!(body("-x? + *r?"), "(block => (+ (- (? x)) (* (? r))))");
        assert_eq!(body("x??"), "(block => (? (? x)))");
        assert_eq!(
            body(
                "let v = f()?
v"
            ),
            "(block (let v (? (call f))) => v)"
        );
        // A `?` can't start a statement.
        assert_eq!(parse_str("fn f() {\n  x\n  ?\n}").1, vec!["E0102"]);
    }

    #[test]
    fn indexing_and_vec_literals() {
        assert_eq!(body("v[i]"), "(block => (index v i))");
        assert_eq!(
            body("v[i][j + 1].x = 2"),
            "(block => (= (. (index (index v i) (+ j 1)) x) 2))"
        );
        assert_eq!(body("&mut v[0]"), "(block => (&mut (index v 0)))");
        assert_eq!(
            body("f()[0].len()"),
            "(block => (method (index (call f) 0) len))"
        );
        assert_eq!(body("vec[]"), "(block => (vec))");
        assert_eq!(
            body("vec[1, a + 2,\n  vec[3],\n]"),
            "(block => (vec 1 (+ a 2) (vec 3)))"
        );
        // `vec[` always starts a literal; `vec` alone is a name.
        assert_eq!(body("vec[0][1]"), "(block => (index (vec 0) 1))");
        assert_eq!(body("vec + 1"), "(block => (+ vec 1))");
        // A `[` on the next line doesn't index.
        assert_eq!(parse_str("fn f() {\n  v\n  [1]\n}").1, vec!["E0102"]);
        assert_eq!(parse_str("fn f() { v[1 }").1, vec!["E0101"]);
    }

    #[test]
    fn generic_types() {
        assert_eq!(
            ok("type N struct { next: Box[N], pair: (Box[int], Box[Box[f64]]) }"),
            "(struct N (next: Box[N]) (pair: (Box[int], Box[Box[f64]])))"
        );
        assert_eq!(
            ok("fn f(a: &Box[P], b: Map[int, bool,]) -> Box[()] {}"),
            "(fn f (a: &Box[P] b: Map[int, bool]) -> Box[()] (block))"
        );
        assert_eq!(ok("fn f(a: Box[]) {}"), "(fn f (a: Box[]) (block))");
        let (_, codes) = parse_str("fn f(a: Box[int) {}");
        assert_eq!(codes, vec!["E0101"]);
    }

    #[test]
    fn type_parameters() {
        assert_eq!(
            ok("fn f[T: A + B, U](x: T) -> U {}"),
            "(fn f[T: A + B, U] (x: T) -> U (block))"
        );
        assert_eq!(
            ok("type S[T] struct { x: T }\ntype E[K: Eq, V] enum { A(k: K, v: V), B }"),
            "(struct S[T] (x: T))\n(enum E[K: Eq, V] (A (k: K) (v: V)) B)"
        );
        assert_eq!(
            ok("impl[T: A] S[T] {\n  fn map[U](self, u: U) -> S[U] {}\n}"),
            "(impl[T: A] S[T] (fn map[U] (self u: U) -> S[U] (block)))"
        );
        // An `impl` for one instance parses; the type checker rejects it.
        assert_eq!(ok("impl S[int] {}"), "(impl S[int])");
        // Line breaks and a trailing comma.
        assert_eq!(
            ok("fn f[\n  T: A +\n    B,\n  U,\n](x: T) {}"),
            "(fn f[T: A + B, U] (x: T) (block))"
        );
        assert_eq!(ok("impl[\n  T\n] S[\n  T,\n] {}"), "(impl[T] S[T])");
    }

    #[test]
    fn type_parameter_errors_recover() {
        // One error each, and the item is still there.
        let one_error = |src: &str, expected: &str| {
            let (dump, codes) = parse_str(src);
            assert_eq!(codes, vec!["E0101"], "{src}");
            assert_eq!(dump, expected, "{src}");
        };
        one_error("fn f[](x: int) {}", "(fn f (x: int) (block))");
        one_error("type S[] struct {}", "(struct S)");
        one_error("impl[] S {}", "(impl S)");
        one_error("fn f[,](x: int) {}", "(fn f (x: int) (block))");
        one_error("fn f[T: ](x: T) {}", "(fn f[T] (x: T) (block))");
        one_error("fn f[T: A +, U]() {}", "(fn f[T: A, U] () (block))");
        one_error("fn f[T U: A]() {}", "(fn f[T, U] () (block))");
        one_error("fn f[1, U]() {}", "(fn f[U] () (block))");
        one_error("fn f[T: G[int], U]() {}", "(fn f[T: G, U] () (block))");
        one_error("fn f[T: Fn(int)](x: T) {}", "(fn f[T: Fn] (x: T) (block))");
        one_error("impl[T] S[T U] {}", "(impl[T] S[T])");
        // Without the `]`, the rest of the header is found by its look.
        one_error("fn f[T(x: T) {}", "(fn f[T] (x: T) (block))");
        one_error("type S[T struct {}", "(struct S[T])");
        one_error("type E[T enum { A }", "(enum E[T] A)");
        one_error(
            "impl[T S[T] {\n  fn g(&self) {}\n}",
            "(impl[T] S[T] (fn g (&self) (block)))",
        );
        one_error("impl[T S {}", "(impl[T] S)");
        one_error(
            "impl[T] S[T {\n  fn g(&self) { v[0] }\n}",
            "(impl[T] S[T] (fn g (&self) (block => (index v 0))))",
        );
        // If it can't be found, only this item is lost.
        one_error("fn f[T\nfn main() {}", "(fn main () (block))");
        one_error("type S[T { x: T }\nfn main() {}", "(fn main () (block))");
        one_error(
            "impl[T {\n  fn g(&self) {}\n}\nfn main() {}",
            "(fn main () (block))",
        );
        one_error("impl[T] S[T\nfn main() {}", "(fn main () (block))");
        one_error(
            "impl S {\n  fn a[T {}\n  fn b() {}\n}",
            "(impl S (fn b () (block)))",
        );
        one_error("fn f[T", "");
    }

    #[test]
    fn type_arguments() {
        // One argument that is also an expression is an index.
        assert_eq!(body("f[int](x)"), "(block => (call (index f int) x))");
        assert_eq!(body("f[&T](x)"), "(block => (call (index f (& T)) x))");
        assert_eq!(
            body("f[&mut T](x)"),
            "(block => (call (index f (&mut T)) x))"
        );
        assert_eq!(body("f[()](x)"), "(block => (call (index f ()) x))");
        assert_eq!(
            body("f[Vec[int]](x)"),
            "(block => (call (index f (index Vec int)) x))"
        );
        assert_eq!(
            body("f[(int, bool)](x)"),
            "(block => (call (index f (tuple int bool)) x))"
        );
        assert_eq!(
            body("S[int].new()"),
            "(block => (method (index S int) new))"
        );
        assert_eq!(body("E[int].Leaf"), "(block => (. (index E int) Leaf))");
        // Several, or one with a comma, can only be types.
        assert_eq!(
            body("f[int, bool](x)"),
            "(block => (call (type-args f int bool) x))"
        );
        assert_eq!(
            body("f[\n  &T,\n  Map[K, V],\n](x)"),
            "(block => (call (type-args f (& T) (type-args Map K V)) x))"
        );
        assert_eq!(body("f[int,](x)"), "(block => (call (type-args f int) x))");
        assert_eq!(
            body("M[K, V].new()"),
            "(block => (method (type-args M K V) new))"
        );
        // `vec[` still starts a literal, and a line break ends the statement.
        assert_eq!(body("f[vec[1]]"), "(block => (index f (vec 1)))");
        assert_eq!(parse_str("fn f() {\n  f\n  [int](x)\n}").1, vec!["E0102"]);
    }

    #[test]
    fn struct_literals_with_type_arguments() {
        assert_eq!(
            body("S[int] { x: 1 }.x"),
            "(block => (. (struct-lit (index S int) (x 1)) x))"
        );
        assert_eq!(
            body("P[K, V] {\n  k,\n  v: 1,\n}"),
            "(block => (struct-lit (type-args P K V) (k k) (v 1)))"
        );
        // In a condition the `{` starts the body, as it does after a name.
        for cond in ["v[i]", "v[i][j]", "f[int](x)", "v[S { i }]"] {
            for kw in ["if", "while", "for x in"] {
                let dump = body(&format!("{kw} {cond} {{ y }}"));
                assert!(dump.ends_with(" (block => y)))"), "{dump}");
            }
            let dump = body(&format!("match {cond} {{ y => 1 }}"));
            assert!(dump.ends_with(" (y => 1)))"), "{dump}");
        }
        assert_eq!(
            body("if (S[int] { x: 1 }).x { }"),
            "(block => (if (. (struct-lit (index S int) (x 1)) x) (block)))"
        );
        assert_eq!(
            body("if f(S[int] { x: 1 }) { }"),
            "(block => (if (call f (struct-lit (index S int) (x 1))) (block)))"
        );
        // Only a name can be a type.
        for src in ["f()[0]", "a.b[0]", "v[0][1]", "self[0]"] {
            let (_, codes) = parse_str(&format!("fn f() {{ {src} {{ x: 1 }} }}"));
            assert_eq!(codes, vec!["E0101"], "{src}");
        }
    }

    #[test]
    fn type_argument_errors_recover() {
        // One error, an `Error` for the whole chain, and `y` is declared.
        for bad in [
            "f[]",
            "f[](x)",
            "f[].a.b(x)?",
            "f[int bool](x)",
            "f[int, 1 +](x)",
            "f[g[]](x)",
            "(f[])(x)",
            "S[] { x: 1 }",
            "S[int] { x 1 }",
            "v[0] { g() }",
        ] {
            let (dump, codes) = parse_str(&format!("fn f() {{\n  let y = {bad}\n  y\n}}"));
            assert_eq!(codes.len(), 1, "{bad}: {codes:?}");
            assert_eq!(dump, "(fn f () (block (let y <error>) => y))", "{bad}");
        }
        assert_eq!(
            parse_str("fn f() { v[] = 1 }"),
            ("(fn f () (block => <error>))".to_string(), vec!["E0101"])
        );
        // Without the `]`, the statement is lost.
        assert_eq!(
            parse_str("fn f() {\n  f[int(x)\n  g()\n}\nfn h() {}").1,
            vec!["E0101"]
        );
    }

    #[test]
    fn enums() {
        assert_eq!(
            ok("type Shape enum {\n  Circle(r: f64)\n  Rect(w: f64, h: f64)\n  Empty\n}"),
            "(enum Shape (Circle (r: f64)) (Rect (w: f64) (h: f64)) Empty)"
        );
        assert_eq!(ok("type E enum {}"), "(enum E)");
        assert_eq!(ok("type E enum { A, B, }"), "(enum E A B)");
        assert_eq!(
            ok("type E enum {\n  A(\n    x: int,\n    y: int,\n  )\n}"),
            "(enum E (A (x: int) (y: int)))"
        );
        let (_, codes) = parse_str("type E enum { A B }");
        assert_eq!(codes, vec!["E0101"]);
    }

    #[test]
    fn structs() {
        assert_eq!(
            ok("type P struct {\n  x: int\n  y: (u8, bool)\n}"),
            "(struct P (x: int) (y: (u8, bool)))"
        );
        assert_eq!(ok("type E struct {}"), "(struct E)");
        assert_eq!(
            ok("type P struct { x: int, y: int, }"),
            "(struct P (x: int) (y: int))"
        );
        assert_eq!(
            body("P { x: 1, y }.x"),
            "(block => (. (struct-lit P (x 1) (y y)) x))"
        );
        assert_eq!(
            body("P {\n  x: 1,\n  y: Q { z: 2 },\n}"),
            "(block => (struct-lit P (x 1) (y (struct-lit Q (z 2)))))"
        );
        // In conditions, `x {` starts the body, but parentheses re-allow literals.
        assert_eq!(
            body("if x { 1 } else { 2 }"),
            "(block => (if x (block => 1) (block => 2)))"
        );
        assert_eq!(
            body("while (P { a: 1 }).a < n { }"),
            "(block => (while (< (. (struct-lit P (a 1)) a) n) (block)))"
        );
        assert_eq!(
            body("if f(P { a: 1 }) { }"),
            "(block => (if (call f (struct-lit P (a 1))) (block)))"
        );
    }

    #[test]
    fn impls_and_methods() {
        assert_eq!(
            ok(
                "impl P {\n  fn new(x: int) -> Self { Self { x } }\n  fn get(&self) -> int { self.x }\n  fn set(&mut self, x: int) { self.x = x }\n  fn take(self) {}\n}"
            ),
            "(impl P \
(fn new (x: int) -> Self (block => (struct-lit Self (x x)))) \
(fn get (&self) -> int (block => (. self x))) \
(fn set (&mut self x: int) (block => (= (. self x) x))) \
(fn take (self) (block)))"
        );
        assert_eq!(body("Self.new(1)"), "(block => (method Self new 1))");
        assert_eq!(parse_str("impl P { 1 }").1, vec!["E0101"]);
    }

    #[test]
    fn errors_recover() {
        // A bad statement is reported and parsing continues with the next one.
        let (dump, codes) = parse_str("fn f() {\n  let = 1\n  1 +\n}\nfn g() { 2 }");
        assert_eq!(codes, vec!["E0101", "E0102"]);
        assert!(dump.ends_with("(fn g () (block => 2))"), "{dump}");
        // A bad type declaration is skipped.
        let (dump, codes) = parse_str("type E union {}\nfn main() {}");
        assert_eq!(codes, vec!["E0101"]);
        assert_eq!(dump, "(fn main () (block))");
        // A bad item doesn't swallow the next `type` or `fn`.
        let (dump, codes) = parse_str("type P struct { x }\ntype Q struct {}\nfn main() {}");
        assert_eq!(codes, vec!["E0101"]);
        assert_eq!(dump, "(struct Q)\n(fn main () (block))");
        // Junk at top level.
        assert_eq!(parse_str("42\nfn main() {}").1, vec!["E0101"]);
        // Two expressions on one line.
        assert_eq!(parse_str("fn f() { a b }").1, vec!["E0101"]);
    }
}
