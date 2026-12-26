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

//! A fetch with a CI job token (plans/Dogfood.md §8.3, docs/interfaces/Pipelines.md "Job tokens"): the token of a running
//! job run reads its repository at its commit, and nothing else. A deployment's fetch token (DG13) is served the same
//! way: the deployment's branch is advertised at its commit, so a target fetching the branch gets that commit as its
//! head (a tag's commit, or an older one, as well as the head), with the commit's history and nothing else. No user is logged in. The request must be an
//! upload-pack of the job's repository; one ref is advertised, `refs/heads/ci`, at the job's commit; every `want` must
//! be that commit, and the fetch must be shallow, no deeper than the conf's `git-ci` `max-fetch-depth`. A push, another
//! repository, another commit and a token whose job has ended are refused.
//!
//! The commit must still be the repository's to give (docs/interfaces/Git-Hosting.md, Reachability): a merge request's
//! run reads the head its merge request has in the run's repository (`refs/merge-requests/<n>/head`, a fork's and a
//! pushed one's alike, and a hidden one's: the token is the only thing that fetches that), any other run a commit a
//! ref the repository's readers read reaches. A commit its ref has left (a forced branch, a replaced or released
//! head) is refused where the store may hold what its readers were never to read: in a fork network, and in a
//! repository that has had a hidden merge request.

use std::collections::HashSet;
use std::io::Read;
use std::sync::Arc;

use gix::ObjectId;

use super::{
    content_type, factory, io_error, no_cache, pack_threads, path, pktline, provider, refuse_http, upload, wants_v2,
    Advertised, AdvertisedRef, GitHttpRequest, GitService, HttpResponder, Refusal,
};
use crate::ci::token;
use crate::{GitProvider, Repo};
use moqui_core::context::Error;
use moqui_core::entity::EntityFacade;

/// The ref a job token's fetch sees.
const JOB_REF: &str = "refs/heads/ci";
/// A fetch request is small: wants, shallow lines and haves.
const MAX_REQUEST: u64 = 1024 * 1024;

/// The job or deploy token of a git request, when it carries one.
pub(super) fn token_of(request: &GitHttpRequest) -> Option<String> {
    token::from_authorization(request.authorization.as_deref())
        .filter(|token| token.starts_with(token::JOB_PREFIX) || token.starts_with(token::DEPLOY_PREFIX))
}

/// What a token's fetch is given: the repository, the commit, the ref advertised at it, and how deep a fetch may go
/// (`None`: the commit's whole history, which a deploy's target keeps).
struct Grant {
    repo: Arc<Repo>,
    commit: ObjectId,
    ref_name: String,
    max_depth: Option<u32>,
}

/// Check a fetch request's lines: each `want` is `commit`, and with `max_depth` a request with wants deepens by a
/// depth of at most that, counted from `commit` (never `deepen-relative`, which counts from the client's shallow
/// commits); with none, a depth is the client's choice.
fn check_request(body: &[u8], commit: &ObjectId, max_depth: Option<u32>) -> Result<(), Error> {
    let mut input = body;
    let (mut wants, mut depth) = (0usize, None);
    let hex = commit.to_string();
    while let Some(packet) = pktline::read(&mut input).map_err(io_error)? {
        let Some(line) = packet.text() else { continue };
        if let Some(rest) = line.strip_prefix("want ") {
            let mut parts = rest.split_whitespace();
            // v0 asks for deepen-relative as a capability of the first want, v2 as an argument (below): from the
            // client's shallow commits it would go deeper than the depth checked here (SEC-GIT-82)
            if parts.next() != Some(hex.as_str()) || parts.any(|cap| cap == "deepen-relative") {
                return Err(Error::new("this token fetches its commit and nothing else"));
            }
            wants += 1;
        } else if line.starts_with("want-ref ")
            || line.starts_with("deepen-since ")
            || line.starts_with("deepen-not ")
            || line == "deepen-relative"
        {
            return Err(Error::new("this token fetches its commit by depth and nothing else"));
        } else if let Some(rest) = line.strip_prefix("deepen ") {
            depth = rest.trim().parse::<u32>().ok();
        }
    }
    if let Some(max_depth) = max_depth {
        if wants > 0 && depth.is_none_or(|depth| depth == 0 || depth > max_depth) {
            return Err(Error::new(format!(
                "a job token's fetch is shallow: --depth of at most {max_depth}"
            )));
        }
    }
    Ok(())
}

/// Whether the job of `auth` still reads `commit`: a merge request's run when the head ref its merge request has in
/// the run's repository reaches it (hidden or not), any other run when a ref every reader of the repository reads
/// does. Where the commits the refs have left are still read by who works in the repository
/// ([`GitProvider::leftovers_readable`]: no fork network, no merge request ever hidden), a commit of the store is
/// enough, as it is for the engine's own read of the pipeline file: every commit there was once a reader's.
fn still_readable(
    provider: &GitProvider,
    entity: &EntityFacade,
    repo: &Repo,
    auth: &token::JobAuth,
    commit: &ObjectId,
) -> Result<bool, Error> {
    let Some(merge_request_id) = &auth.merge_request_id else {
        // what every reader of the repository fetches: the heads of the merge requests that are not hidden too
        return Ok(provider.reachable(repo, commit)? || left_readable(provider, repo, commit)?);
    };
    let num = {
        let _rows = crate::rows_guard();
        crate::ci::queue::merge_request(entity, merge_request_id)?
            .filter(|row| crate::text(row.get("repositoryId")).as_deref() == Some(auth.repository_id.as_str()))
            .and_then(|row| crate::long(row.get("mergeRequestNum")))
    };
    let head = match num {
        Some(num) => repo.store.read_ref(&crate::reach::merge_request_ref(num))?,
        None => None,
    };
    let Some(head) = head else {
        // no such merge request in this repository, or its ref was released
        return left_readable(provider, repo, commit);
    };
    if crate::revwalk::is_ancestor(repo.store.as_ref(), commit, &head)? {
        return Ok(true);
    }
    left_readable(provider, repo, commit)
}

/// The compatibility rule of reads by id, for a commit its ref has left.
fn left_readable(provider: &GitProvider, repo: &Repo, commit: &ObjectId) -> Result<bool, Error> {
    Ok(provider.leftovers_readable(&repo.definition.id)?
        && matches!(repo.store.find(commit)?, Some((gix::objs::Kind::Commit, _))))
}

/// Serve a git HTTP request that carries a job token or a deploy token, `token`.
pub(super) fn serve(request: &GitHttpRequest, token: &str, body: &mut dyn Read, out: &mut dyn HttpResponder) {
    let granted = if token.starts_with(token::DEPLOY_PREFIX) {
        deploy_grant(request, token)
    } else {
        job_grant(request, token)
    };
    match granted {
        Ok(grant) => answer(request, &grant, body, out),
        Err(refusal) => {
            tracing::info!(repository = %request.repository, "git request with a CI token refused: {}", refusal.message());
            refuse_http(out, &refusal);
        }
    }
}

/// A job token's fetch: its job's repository at its commit, shallow ([`JOB_REF`]).
fn job_grant(request: &GitHttpRequest, job_token: &str) -> Result<Grant, Refusal> {
    let provider = provider()?;
    if !request.secure {
        return Err(Refusal::Forbidden(super::INSECURE_CREDENTIALS.into()));
    }
    let entity = factory()?
        .entity()
        .ok_or_else(|| Refusal::Unavailable("no entity facade".into()))?;
    // a job that ended (cancelled, timed out) is 410 and no failed sign-in, as the runner REST answers it: a
    // runner fetching after a cancel is no guesser; only a token this server never made counts as one
    let auth =
        match token::job_token(&entity, job_token).map_err(|err| Refusal::Unavailable(err.message().to_string()))? {
            token::JobToken::Running(auth) => auth,
            token::JobToken::Ended => {
                return Err(Refusal::Gone("the job token's job has ended".into()));
            }
            token::JobToken::Unknown => {
                moqui_core::web::note_auth_failure();
                return Err(Refusal::Unauthenticated("the job token is not valid".into()));
            }
        };
    moqui_core::web::note_token_verified();
    if request.service != GitService::UploadPack {
        return Err(Refusal::Forbidden("a job token does not push".into()));
    }
    if path::resolve(&request.repository).as_deref() != Some(auth.repository_id.as_str()) {
        return Err(Refusal::Forbidden("the job token is for another repository".into()));
    }
    let repo = provider
        .repo(&auth.repository_id)
        .map_err(|err| Refusal::Unavailable(err.message().to_string()))?;
    let commit = ObjectId::from_hex(auth.commit_id.as_bytes())
        .map_err(|_| Refusal::Unavailable("the job's commit id does not read".into()))?;
    let readable = still_readable(&provider, &entity, &repo, &auth, &commit)
        .map_err(|err| Refusal::Unavailable(err.message().to_string()))?;
    if !readable {
        return Err(Refusal::Forbidden(
            "the job's commit is no longer its repository's to give".into(),
        ));
    }
    Ok(Grant {
        repo,
        commit,
        ref_name: JOB_REF.to_string(),
        max_depth: Some(crate::ci::limits().max_fetch_depth),
    })
}

/// A deploy token's fetch (DG13): the deployment's repository, its branch advertised at its commit, with the commit's
/// history; while its deploy step posts only. The commit must still be the repository's to give, as a job's.
fn deploy_grant(request: &GitHttpRequest, deploy_token: &str) -> Result<Grant, Refusal> {
    let provider = provider()?;
    if !request.secure {
        return Err(Refusal::Forbidden(super::INSECURE_CREDENTIALS.into()));
    }
    let entity = factory()?
        .entity()
        .ok_or_else(|| Refusal::Unavailable("no entity facade".into()))?;
    let auth = match token::deploy_token(&entity, deploy_token)
        .map_err(|err| Refusal::Unavailable(err.message().to_string()))?
    {
        token::DeployToken::Active(auth) => auth,
        token::DeployToken::Unknown => {
            moqui_core::web::note_auth_failure();
            return Err(Refusal::Unauthenticated("the deploy token is not valid".into()));
        }
    };
    moqui_core::web::note_token_verified();
    if request.service != GitService::UploadPack {
        return Err(Refusal::Forbidden("a deploy token does not push".into()));
    }
    if path::resolve(&request.repository).as_deref() != Some(auth.repository_id.as_str()) {
        return Err(Refusal::Forbidden("the deploy token is for another repository".into()));
    }
    let repo = provider
        .repo(&auth.repository_id)
        .map_err(|err| Refusal::Unavailable(err.message().to_string()))?;
    let commit = ObjectId::from_hex(auth.commit_id.as_bytes())
        .map_err(|_| Refusal::Unavailable("the deployment's commit id does not read".into()))?;
    let readable = (|| -> Result<bool, Error> {
        Ok(provider.reachable(&repo, &commit)? || left_readable(&provider, &repo, &commit)?)
    })()
    .map_err(|err| Refusal::Unavailable(err.message().to_string()))?;
    if !readable {
        return Err(Refusal::Forbidden(
            "the deployment's commit is no longer its repository's to give".into(),
        ));
    }
    Ok(Grant {
        repo,
        commit,
        ref_name: auth.ref_name,
        max_depth: None,
    })
}

/// Answer a granted fetch: the one ref at the commit, and what the request asks within the grant.
fn answer(request: &GitHttpRequest, grant: &Grant, body: &mut dyn Read, out: &mut dyn HttpResponder) {
    let (repo, commit) = (&grant.repo, grant.commit);
    let mut headers = vec![("Content-Type", content_type(request.service, request.advertise))];
    headers.extend(no_cache());
    if out.head(200, &headers).is_err() {
        return;
    }
    let advertised = Advertised {
        head: Some(commit),
        branch_ref: grant.ref_name.clone(),
        refs: vec![AdvertisedRef {
            name: grant.ref_name.clone(),
            id: commit,
            peeled: None,
        }],
        review: Vec::new(),
        shallow: grant.repo.store.shallow_commits().unwrap_or_default(),
    };
    // what the token reads: the commit and its ancestors within the grant's depth (a job's `max-fetch-depth`; a
    // deployment's, the commit's whole history), the most a fetch of it gives. Only the commit is wanted
    // (`check_request`); a `have` and a client's shallow commit (a deepened fetch's) are answered within that alone:
    // what else the store holds is not this token's to learn (SEC-GIT-82)
    let within: std::cell::OnceCell<Result<HashSet<ObjectId>, String>> = std::cell::OnceCell::new();
    let only = |ids: &[ObjectId]| -> Result<HashSet<ObjectId>, Error> {
        if ids.iter().all(|id| *id == commit) {
            return Ok(ids.iter().copied().collect());
        }
        let near = within.get_or_init(|| {
            let depth = grant.max_depth.unwrap_or(u32::MAX).max(1);
            super::plan::by_depth(repo.store.as_ref(), &[commit], depth, &HashSet::new())
                .map(|(boundary, inside)| inside.into_iter().chain(boundary).collect())
                .map_err(|err| err.message().to_string())
        });
        match near {
            Ok(near) => Ok(ids.iter().filter(|id| near.contains(*id)).copied().collect()),
            Err(why) => Err(Error::new(why.clone())),
        }
    };
    let v2 = wants_v2(request.git_protocol.as_deref());
    let outcome = (|| -> Result<(), Error> {
        let out = out.body();
        if request.advertise {
            if v2 {
                return upload::advertise_v2(out);
            }
            pktline::text(out, &format!("# service={}", request.service.name())).map_err(io_error)?;
            pktline::flush(out).map_err(io_error)?;
            return upload::advertise_v0(out, &advertised);
        }
        let mut bytes = Vec::new();
        body.take(MAX_REQUEST + 1).read_to_end(&mut bytes).map_err(io_error)?;
        if bytes.len() as u64 > MAX_REQUEST {
            return Err(Error::new("the fetch request is too large"));
        }
        check_request(&bytes, &commit, grant.max_depth)?;
        let mut input: &[u8] = &bytes;
        if v2 {
            upload::serve_v2(
                repo.store.as_ref(),
                &advertised,
                &only,
                &mut input,
                out,
                true,
                pack_threads(),
            )
        } else {
            upload::upload_v0(
                repo.store.as_ref(),
                &advertised,
                &only,
                &mut input,
                out,
                true,
                pack_threads(),
            )
        }
    })();
    if let Err(err) = outcome {
        tracing::warn!(repository = %request.repository, "git fetch with a CI token failed: {err}");
        let out = out.body();
        let _ = pktline::text(out, &format!("ERR {}", err.message()));
        let _ = std::io::Write::flush(out);
    }
}

#[cfg(test)]
#[path = "job_fetch_tests.rs"]
mod tests;
