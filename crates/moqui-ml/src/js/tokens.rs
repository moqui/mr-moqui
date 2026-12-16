/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! Tokens (plans/archive/Machine-Learning.md §2.1.2): `tokenizer(file, dir or GGUF state dict)` with Hugging Face's
//! `encode(text, {add_special_tokens, split_special_tokens})` (ids as an `Int32Array`; `split_special_tokens` encodes
//! a special token's text in untrusted text as ordinary text), `decode(ids, {skip_special_tokens})`, `token_to_id` and
//! `id_to_token`, and `added_tokens` (the texts of its added tokens). A file must be inside the model's directory.

use std::rc::Rc;

use quickjs_oxide::engine::api::core::{Context, JsResult, ObjectRef, Scope, TypedArrayKind, Value};

use super::convert::{arg_string, get_bool, numbers_of, opts_at, value_array};
use super::weights::{inside, resolve, root_of, Dict};
use super::{func, getter, string, Fail, Ml, Res};
use crate::tokenizer::Tokenizer;

fn this_tokenizer(s: &mut Scope<'_>, what: &str) -> Res<Rc<Tokenizer>> {
    s.this_host_data::<Tokenizer>()?
        .ok_or_else(|| Fail::Type(format!("Tokenizer.{what}: the receiver is not a tokenizer")))
}

/// Token ids as an `Int32Array`.
pub(crate) fn ids_array(s: &mut Scope<'_>, ids: &[u32]) -> Res<Value> {
    let as_i32: Vec<i32> = ids.iter().map(|&i| i as i32).collect();
    let buffer = s.new_array_buffer(bytemuck::cast_slice(&as_i32))?;
    Ok(Value::Object(s.new_typed_array(
        TypedArrayKind::Int32,
        &buffer,
        0,
        Some(as_i32.len()),
    )?))
}

fn open(s: &mut Scope<'_>, ml: &Ml) -> Res<Tokenizer> {
    if let Some(dict) = s.arg_host_data::<Dict>(0)? {
        return match &*dict {
            Dict::Loaded(sd) => match sd.gguf_meta() {
                Some(meta) => Ok(Tokenizer::from_gguf(meta)?),
                None => Err(Fail::Type(
                    "tokenizer: only a GGUF state dict holds a vocabulary".to_string(),
                )),
            },
            Dict::Made { .. } => Err(Fail::Type(
                "tokenizer: only a GGUF state dict holds a vocabulary".to_string(),
            )),
        };
    }
    let name = arg_string(s, 0, "tokenizer")?;
    root_of(ml, "tokenizer")?;
    let path = inside(ml, &resolve(ml, &name))?;
    if path.is_dir() {
        // each file the directory's tokenizer reads, checked inside the model's directory after symlinks
        let json = path.join("tokenizer.json");
        if json.exists() {
            return Ok(Tokenizer::from_file(&inside(ml, &json)?)?);
        }
        let vocab = inside(ml, &path.join("vocab.json"))?;
        let merges = inside(ml, &path.join("merges.txt"))?;
        let config = path.join("tokenizer_config.json");
        let config = if config.exists() {
            Some(inside(ml, &config)?)
        } else {
            None
        };
        return Ok(Tokenizer::from_vocab_merges(&vocab, &merges, config.as_deref())?);
    }
    if crate::weights::has_ext(&path, "gguf") {
        let options = crate::weights::LoadOptions {
            root: ml.env.root.clone(),
            // as the model's own load (ec.ml.load), so a GGUF the script holds is the same load
            map_weights: ml.env.map_weights,
            ..crate::weights::LoadOptions::default()
        };
        let sd = crate::weights::load(&[path], &options)?;
        let meta = sd
            .gguf_meta()
            .ok_or_else(|| Fail::Error("tokenizer: the GGUF file has no metadata".to_string()))?;
        return Ok(Tokenizer::from_gguf(meta)?);
    }
    Ok(Tokenizer::from_file(&path)?)
}

pub(crate) fn install(context: &mut Context, ml: &Rc<Ml>, target: &ObjectRef) -> JsResult<()> {
    func(context, ml, target, "tokenizer", 1, |s, ml| {
        let tokenizer = open(s, ml)?;
        Ok(Value::Object(s.new_host_object(tokenizer, Some(&ml.protos.tokenizer))?))
    })?;
    let proto = ml.protos.tokenizer.clone();
    func(context, ml, &proto, "encode", 2, |s, _| {
        let t = this_tokenizer(s, "encode")?;
        let text = arg_string(s, 0, "Tokenizer.encode")?;
        let opts = opts_at(s, 1)?;
        let special = get_bool(s, opts.as_ref(), "add_special_tokens", true)?;
        let split = get_bool(s, opts.as_ref(), "split_special_tokens", false)?;
        let ids = t.encode_with(&text, special, split)?;
        ids_array(s, &ids)
    })?;
    func(context, ml, &proto, "decode", 2, |s, _| {
        let t = this_tokenizer(s, "decode")?;
        let ids_v = s.arg(0);
        let ids: Vec<u32> = numbers_of(s, &ids_v, "Tokenizer.decode ids")?
            .into_iter()
            .map(|v| v.max(0.0) as u32)
            .collect();
        let opts = opts_at(s, 1)?;
        let skip = get_bool(s, opts.as_ref(), "skip_special_tokens", false)?;
        string(&t.decode(&ids, skip)?)
    })?;
    func(context, ml, &proto, "token_to_id", 1, |s, _| {
        let t = this_tokenizer(s, "token_to_id")?;
        let token = arg_string(s, 0, "Tokenizer.token_to_id")?;
        Ok(t.token_to_id(&token)
            .map_or(Value::Null, |id| Value::number(f64::from(id))))
    })?;
    func(context, ml, &proto, "id_to_token", 1, |s, _| {
        let t = this_tokenizer(s, "id_to_token")?;
        let id = super::convert::arg_usize(s, 0, "Tokenizer.id_to_token")?;
        match t.id_to_token(id as u32) {
            Some(token) => string(&token),
            None => Ok(Value::Null),
        }
    })?;
    getter(context, ml, &proto, "vocab_size", |s, _| {
        let t = this_tokenizer(s, "vocab_size")?;
        Ok(Value::number(t.vocab_size() as f64))
    })?;
    getter(context, ml, &proto, "added_tokens", |s, _| {
        let t = this_tokenizer(s, "added_tokens")?;
        let texts: Vec<Value> = t.added_tokens().iter().map(|text| string(text)).collect::<Res<_>>()?;
        value_array(s, texts)
    })?;
    Ok(())
}
