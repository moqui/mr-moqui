# Outside answers: questions of people from outside

A person from outside the organization, with an account that holds `EXTERNAL_USER`, has no model working for them. This is the
one exception: they ask a question, and a model answers it once from articles that are published anyway. It is off, and a
component must supply the articles and the place to ask. The code is `crates/moqui-llm/src/outside.rs`; the services are in
`org.moqui.agent.OutsideServices`.

## Switching it on

All of these are needed. While one is missing every question ends with `unavailable`, and the log says why.

1. A component names its source service and its brief in its `MoquiConf.xml`:

   ```xml
   <llm-facade>
       <outside-answers sources-service="my.HelpServices.find#HelpSources" brief="component://my/help/BRIEF.md"/>
   </llm-facade>
   ```

   The service implements `find#Sources`. It runs as the person who asks, so it finds only what they may read. The brief says who
   answers and in what manner. It follows the framework's fixed rules (`prompt/outside-answer.md`). Write nothing in it that must
   stay secret, as the person who asks may get the model to say it.
2. The group of the people who may ask has the permission `AgentAskOutside`, and rows that allow it `ask#Question` and the source
   service. The permission counts only together with `EXTERNAL_USER`, and never for a [guarded account](Guarded-Accounts.md).
3. A model is bound to the feature `outside-answer`, on System › LLM and Agents › Models or with
   `<bind feature="outside-answer" model="..."/>`. No other model takes its place when none is bound. Bind a chat model that
   answers well within 45 seconds without reasoning, as reasoning counts in the 600 tokens an answer may take. A large model of the
   built-in engine that is not loaded may take longer than that to load: the first question then ends with `unavailable`, and the next is
   answered. A model that was not used for `ml@idle-unload-minutes` is unloaded, so this comes back after a quiet time. Raise that
   setting where it matters.
4. `llm-facade/outside-answers@enabled` is `true`. All its attributes are read at each question.

`ask#Question` is called where no transaction is open: a transition needs `begin-transaction="false"`.

## Where the model may be

By default only inside the organization's network. The endpoint must be marked local, and its address, with that of every
helper of a pool, must resolve only to addresses of a network of one's own: loopback, `10.0.0.0/8`, `172.16.0.0/12`,
`192.168.0.0/16`, `100.64.0.0/10` (a private overlay network) and `fc00::/7`. A name that does not resolve is refused. The
built-in engine is inside. The call goes there directly, past any proxy of the environment, and is held to the same: it looks the
name up again and connects to no other address. Some container hosts are reached at an address that is not on the list
(`198.18.0.0/15`, `169.254.0.0/16`, `240.0.0.0/4` or `0.0.0.0/8`), as those also lead elsewhere. Such an endpoint is refused, and the
log names the address: give the model's server an address of the list.

To use a model elsewhere, name its origin: `remote-origin="https://api.example.com"`. Only the conf can do that, so somebody who
edits an endpoint on the Models page cannot send the questions to another place. The person is told the host first: when the page
showed another host, or none, the question ends with `notice` and is not sent.

What this does not prove: a program at an inside address may itself pass the words on to a model elsewhere. Know what runs at the
address you bind.

## Limits

| Attribute | Default | Counts |
| --- | --- | --- |
| `user-per-minute` | `3` | One person's questions in 60 seconds |
| `user-daily` | `20` | One person's in 24 hours |
| `site-daily` | `300` | Everybody's in 24 hours |
| `max-concurrent` | `2` | Questions in progress; a person has one at a time |

They hold over all servers of a cluster. Each question that is accepted counts, also one that ends without an answer. `0`, or
what is no number, allows nothing. One question is one model call of at most 5 articles of 4,000 characters each and 600 tokens
of answer, so these limits also bound the cost. `LlmQuota` is not asked.

The limits are the control on misuse. A question can add a request of another kind to words that find an article, and a model may
follow it.

## What is found, and what is shown

With no article no model is asked. How articles are found is the source service's choice. mr-three's asks Mantle's help search, which
goes by the words of titles and published texts and finds none for a question that shares only common words with an article, unless
they are the article's whole title. These searches do not count against the visitor's searches on the Support page. No
search by words finds everything, so the rows that end with `noArticle` tell which articles, or which words in them, are missing.

An answer is shown only when the model says that the articles answer the question, and names one of them. Web addresses, mail
addresses and phone numbers it writes are taken out, and so are the ids of its sources, where it lists them. The links are this
server's own. Amounts, times, dates and abbreviations stay in English, Spanish, German and French; a name with a last part that is
not known (`Tagen.danach`) is taken for words. The words can still be wrong, also because an article is, so the page that shows
them says that they are no promise.

| State | Meaning |
| --- | --- |
| `answered` | With `answer`, to be shown as text and never as HTML or Markdown, and `links` |
| `notFound`, `noArticle` | The articles do not answer it; there was none |
| `invalid` | Empty, or over 300 characters |
| `notice` | Show `host` in the notice, and let the person ask again |
| `tooMany`, `busy` | The person's limit; the site's, or a question in progress |
| `unavailable` | Not set up, or something failed |

## What is kept

`AgentOutsideQuestion` keeps the account, the question and the answer. The daily job `clean_AgentData_daily` deletes a row after
13 days, so a page can promise 14. This is no setting. A model call's `LlmCall` row has no account, no words and no error text,
and the log has only the question's id and its state.

The page that asks may keep more. One that puts the answer into the web session, to show it on the page loaded next, has it in the
session's row (`moqui.server.HttpSession`) until it is taken out or the session ends: 60 minutes without a request as shipped, and never with
`session-config@timeout` at 0. mr-three's town does so, and shows none that is older than five minutes.

Staff read them on System › LLM and Agents › Outside Questions, which needs `AgentAudit` beside the `AgentAdmin` of everything
there. As shipped `ADMIN` has both. An agent has neither the page nor the permission, whoever it works for. The list has the date, the account, the state and the titles of
the articles found, by state and date, and never the words. *Read* shows one question and its answer, by `get#Question`, which writes
a row of `AgentAuditLog` each time, also when the page is loaded again. It refuses an agent too, and the words are
[kept from AI](Assist.md#ai-opt-out). Both leave out what is older than 14 days.

An administrator can list, export or delete the rows with the generic data tools, which log no reading.
