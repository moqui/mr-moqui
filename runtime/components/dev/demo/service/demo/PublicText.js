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
// What a visitor of a demo server may put on its public sites (README.md, "The public sites"; SEC-DEV-201): never text of
// their own. A post is generated here from a seed, the only thing a form submits (demo-post:<seed>), so the same seed gives
// the same post in a preview and when it is published; anything else submitted gives a post of a new seed. What a seed
// makes no sense for (a theme, a page, a product's text, a commit) is refused.
// Used by service/Demo.secas.xml, service/Demo.gitecas.xml, entity/Demo.eecas.xml and the forum reply's form.
// hemp: demo:process/KeepPublicSites

const PREFIX = "demo-post:"
const SEEDS = 4294967296
const REFUSED = "This shows on the demo's public sites, so it cannot be changed on this demo server."
const adjectives = ["amber", "brisk", "calm", "copper", "dapper", "eager", "fuzzy", "gentle", "hazel", "indigo", "jolly", "keen",
    "lively", "mellow", "nimble", "olive", "plucky", "quiet", "rustic", "silver", "tidy", "upbeat", "velvet", "witty"]
const animals = ["badger", "beaver", "camel", "dolphin", "egret", "falcon", "gecko", "heron", "ibis", "jackal", "koala", "lemur",
    "marmot", "newt", "otter", "panda", "quail", "raven", "seal", "tapir", "urchin", "vole", "walrus", "zebra"]
const things = ["anchor", "basket", "candle", "drum", "easel", "fiddle", "garden", "hammer", "island", "jigsaw", "kettle",
    "lantern", "mirror", "notebook", "orchard", "paddle", "quilt", "ribbon", "saddle", "teapot", "umbrella", "violin",
    "window", "yarn"]

// a seed's numbers, 0 to below 1 (mulberry32): the same on every run, which Math.random is not
function numbers(seed) {
    let state = seed >>> 0
    return () => {
        state = (state + 0x6D2B79F5) >>> 0
        let mixed = Math.imul(state ^ (state >>> 15), state | 1)
        mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61)
        return ((mixed ^ (mixed >>> 14)) >>> 0) / SEEDS
    }
}
// whether a text is one that post makes, as it is or as the paragraph a forum renders of it
const madeOf = [adjectives, animals, things].map((words) => `(?:${words.join("|")})`).join(" ")
const GENERATED = new RegExp(`^\\s*(?:<p>)?(?:Demo post: ${madeOf}|This is a demo post from the MR Moqui demo server\\. Its words to know it by: ${madeOf}\\.)(?:</p>)?\\s*$`)
const generated = (text) => GENERATED.test(String(text ?? ""))
const newSeed = () => Math.floor(Math.random() * SEEDS)
// the seed of a form's demo-post:<seed>, or null for anything else
function seedOf(text) {
    const found = /^demo-post:(\d{1,10})$/.exec(String(text ?? "").trim())
    const seed = found ? Number(found[1]) : NaN
    return seed < SEEDS ? seed : null
}
// {seed, value, title, body} of a seed: value is what a form submits for it
function post(seed) {
    const next = numbers(seed)
    const one = (words) => words[Math.floor(next() * words.length)]
    const words = `${one(adjectives)} ${one(animals)} ${one(things)}`
    return {seed, value: PREFIX + seed, title: `Demo post: ${words}`,
        body: `This is a demo post from the MR Moqui demo server. Its words to know it by: ${words}.`}
}

// the post a page's form shows: of the seed submitted before, else of a new one, the same one for the whole page (the
// form's fields each ask for it)
function shown(context, name) {
    const given = seedOf(context.get(name))
    if (given != null) return post(given)
    const shared = context.getSharedMap(), key = "demoPostOf_" + name
    if (shared[key] == null) shared[key] = newSeed()
    return post(Number(shared[key]))
}

// Whether a visitor is at work, whoever they are signed in as: the demo data's own services write real text to the same
// places (as John Doe), and a data load has no user.
function visitor() {
    return !!ec.user.userId && !Array.from(ec.artifactExecution.getStack())
        .some((frame) => /(^|\.)[A-Za-z]*DemoServices\.(load|run)#/.test(String(frame.name)))
}

// The text fields of a call generated: `names` is {body, title}, the parameters that hold them, and `input` true when they
// are in the service's one map parameter. A title is generated only where one is given; `drop` are fields taken out.
function generate(parameters, {body = "body", title = "title", input = true, drop = []} = {}) {
    if (!visitor()) return
    const given = (input ? parameters.input : parameters) || {}
    const made = post(seedOf(given[body]) ?? seedOf(given[title]) ?? newSeed())
    const changed = {}
    if (body && given[body] != null) changed[body] = made.body
    if (title && given[title] != null) changed[title] = made.title
    for (const name of drop) if (given[name] != null) changed[name] = null
    if (input) parameters.input = Object.assign({}, given, changed)
    else for (const name of Object.keys(changed)) parameters[name] = changed[name]
}

function refuse() {
    if (visitor()) ec.message.addError(REFUSED)
}

// ===== records the public sites read as they are =====
const STORE = "mantle.product.store."
const CATEGORY = "mantle.product.category."
const has = (entityName, fields) => {
    const find = ec.entity.find(entityName)
    for (const name of Object.keys(fields)) find.condition(name, fields[name])
    return find.useCache(false).disableAuthz().count() > 0
}
const list = (entityName, field, value) => Array.from(ec.entity.find(entityName).condition(field, value).useCache(false).disableAuthz().list())

// in a store's publications, itself or as a variant of one that is
function productPublic(productId) {
    if (!productId) return false
    return has(STORE + "ProductStoreProduct", {productId}) || list("mantle.product.ProductAssoc", "toProductId", productId)
        .some((row) => row.productAssocTypeEnumId === "PatVariant" && has(STORE + "ProductStoreProduct", {productId: row.productId}))
}
// in a store's category tree
function categoryPublic(productCategoryId, depth = 0) {
    if (!productCategoryId || depth > 8) return false
    return has(STORE + "ProductStoreCategory", {productCategoryId}) || list(CATEGORY + "ProductCategoryRollup", "productCategoryId", productCategoryId)
        .some((row) => categoryPublic(row.parentProductCategoryId, depth + 1))
}
const featurePublic = (productFeatureId) => list("mantle.product.feature.ProductFeatureAppl", "productFeatureId", productFeatureId)
    .some((row) => productPublic(row.productId))
const issue = (workEffortId) => has("mantle.smithy.SmithyIssue", {workEffortId})

const community = (siteId) => has("mantle.forum.ForumCategory", {siteId})

// ===== the public sites' Support pages =====
const SUPPORT = "mantle.request.support."
const SOURCE = SUPPORT + "ServiceKnowledgeSource"
const PAGE = "moqui.resource.wiki.WikiPage"
const known = (entityName) => ec.entity.getEntityDefinition(entityName) != null
const inForce = (row) => !row.thruDate || Number(row.thruDate) > Number(ec.user.nowTimestamp)
// the knowledge sources of a wiki space whose articles customers or anyone read
const shownSources = (wikiSpaceId) => wikiSpaceId && known(SOURCE)
    ? list(SOURCE, "wikiSpaceId", wikiSpaceId).filter((row) => row.audienceEnumId !== "RecInternal" && inForce(row)) : []
// A source for customers, or any source of a space that has one: an internal source keeps its part of the space from it.
const sourcePublic = (row) => !!row && ((!!row.audienceEnumId && row.audienceEnumId !== "RecInternal") || shownSources(row.wikiSpaceId).length > 0)
// a page (or a place for one) under a source for customers, or in a site's space of articles, published or not
function pagePublic(row) {
    if (!row?.wikiSpaceId) return false
    const path = String(row.pagePath || "")
    if (shownSources(row.wikiSpaceId).some((source) => {
        const prefix = String(source.pagePathPrefix || "").replace(/^\/+|\/+$/g, "")
        return !prefix || path === prefix || path.startsWith(prefix + "/")
    })) return true
    return known("mantle.public.PublicSite") && has("mantle.public.PublicSite", {publishingWikiSpaceId: row.wikiSpaceId})
}
const pageOf = (wikiPageId) => wikiPageId ? list(PAGE, "wikiPageId", wikiPageId)[0] : null
// the queues a customer chooses from, by name
const queuePublic = (requestCategoryId) => has(SUPPORT + "SupportAppQueue", {requestCategoryId}) ||
    has(SUPPORT + "ServicePolicy", {defaultCategoryId: requestCategoryId})
// a form that a customer answers: a case template, the feedback on a case, and one with a publication in force
const formPublic = (formId) => list("moqui.screen.form.DbForm", "formId", formId)
    .some((row) => ["DbfpCaseTemplate", "DbfpCaseFeedback"].includes(row.purposeEnumId)) || (known(PUBLICATION) &&
        list(PUBLICATION, "formId", formId).some((row) => row.fromDate && inForce(row)))
const questionPublic = (row, audienceEnumId) => audienceEnumId === "RecExternal" && formPublic(row.formId)
const optionPublic = (row) => list("moqui.screen.form.DbFormField", "formId", row.formId)
    .some((field) => field.fieldName === row.fieldName && questionPublic(row, field.audienceEnumId))

// ===== a site's Marketing pages, where one is mounted =====
const PUBLICATION = "mantle.party.FormPublication"
const REGISTRATION = "mantle.work.registration."
const LIST_POLICY = "mantle.marketing.contact.ContactListPolicy"
const LEAD_RULE = "mantle.marketing.lead.MarketingLeadRule"
const leadRuleShows = (row) => list(PUBLICATION, "formPublicationId", row.recordId).some(({fromDate}) => !!fromDate)
const offerPublic = (fields) => has(REGISTRATION + "EventRegistrationOffer", {...fields, statusId: "EroPublished"})

// a store that a site shows, or would once it is published
const storePublic = (productStoreId) => !!productStoreId && has("mantle.public.PublicSiteApp", {appCode: "shop", targetId: productStoreId})
const RECURRING = "mantle.product.subscription.StoreRecurringOffer"
const METHOD = "mantle.shipment.carrier.CarrierShipmentMethod"

// by entity: the fields that show (none: every write is refused) when a row is updated, or created too with `create`, whether
// the row's record is public, and `generated` where a generated text may be put in them. A public record is not deleted
// either; `shows` says whether a row is one where `isPublic` is of the text a write gives it
const guarded = {
    "mantle.product.Product": {fields: ["productName", "description", "comments"], isPublic: (row) => productPublic(row.productId)},
    "mantle.product.ProductContent": {isPublic: (row) => productPublic(row.productId)},
    "mantle.product.feature.ProductFeatureAppl": {isPublic: (row) => productPublic(row.productId)},
    "mantle.product.feature.ProductFeature": {fields: ["description", "abbrev"], isPublic: (row) => featurePublic(row.productFeatureId)},
    "mantle.product.category.ProductCategory": {fields: ["categoryName", "description"], isPublic: (row) => categoryPublic(row.productCategoryId)},
    "mantle.product.category.ProductCategoryContent": {isPublic: (row) => categoryPublic(row.productCategoryId)},
    "mantle.product.category.ProductCategoryRollup": {isPublic: (row) => categoryPublic(row.parentProductCategoryId)},
    // the variants of a published product, which show with it
    "mantle.product.ProductAssoc": {isPublic: (row) => row.productAssocTypeEnumId === "PatVariant" &&
        has(STORE + "ProductStoreProduct", {productId: row.productId})},
    "mantle.product.store.ProductStoreProduct": {isPublic: () => true},
    "mantle.product.store.ProductStoreCategory": {isPublic: () => true},
    "mantle.product.store.ProductStore": {fields: ["storeName"], isPublic: () => true},
    // a promotion's line in a cart, a subscription's name (a change makes a new row, which may keep it), and the delivery that a
    // checkout offers
    [STORE + "ProductStorePromotion"]: {fields: ["itemDescription"], create: true, isPublic: (row) => storePublic(row.productStoreId)},
    [RECURRING]: {fields: ["offerName"], create: true, isPublic: (row) => storePublic(row.productStoreId) &&
        !has(RECURRING, {productStoreId: row.productStoreId, offerName: row.offerName}), shows: (row) => storePublic(row.productStoreId)},
    [STORE + "ProductStoreShipOption"]: {isPublic: (row) => storePublic(row.productStoreId)},
    [METHOD]: {fields: ["description", "carrierPartyId"], create: true, isPublic: () => true},
    "mantle.product.ProductReview": {fields: ["statusId", "productReview", "displayName"], isPublic: () => true},
    // not its generation, which a change anywhere in the store advances
    "mantle.public.PublicSite": {fields: ["name", "theme", "statusId", "subscriptionUrl"], isPublic: () => true},
    "mantle.public.PublicSiteHost": {isPublic: () => true},
    // the apps it serves, and of what
    "mantle.public.PublicSiteApp": {isPublic: () => true},
    // a site's page: what its visitors and a search engine read of it, its address, and the text it shows
    "mantle.public.PublicSitePage": {fields: ["title", "seoTitle", "seoDescription", "socialImageUrl", "routePath", "wikiPageId", "versionName"],
        create: true, isPublic: () => true},
    // a forum's post, whatever writes its row (a message's REST path, a note, a split topic's title), a category's name, and
    // whom the posts are by
    "mantle.party.communication.CommunicationEvent": {fields: ["subject", "body"], generated: true,
        isPublic: (row) => has("mantle.forum.ForumPostState", {communicationEventId: row.communicationEventId})},
    "mantle.marketing.contact.ContactList": {fields: ["contactListName", "description", "comments"],
        isPublic: (row) => has("mantle.forum.ForumCategory", {contactListId: row.contactListId}) ||
            has(LIST_POLICY, {contactListId: row.contactListId, publicOffer: "Y"})},
    "mantle.public.PublicSiteProfile": {fields: ["handle", "displayName", "avatarId", "bio"], create: true, isPublic: (row) => community(row.siteId)},
    "mantle.work.effort.WorkEffort": {fields: ["workEffortName", "location"],
        isPublic: (row) => issue(row.workEffortId) || offerPublic({workEffortId: row.workEffortId})},
    // the articles of a Support page, a source of them and what an unsaved one would show; what only staff read is free
    [SOURCE]: {isPublic: (row, original) => sourcePublic(row) || sourcePublic(original)},
    [PAGE]: {fields: ["publishedVersionName", "pagePath", "wikiSpaceId"], create: true,
        isPublic: (row, original) => pagePublic(row) || pagePublic(original)},
    "moqui.resource.wiki.WikiPageHistory": {isPublic: (row) => pagePublic(pageOf(row.wikiPageId))},
    // what a customer chooses from there: the queues offered, their names, the questions asked, and a case's status in words
    [SUPPORT + "SupportAppSetting"]: {isPublic: () => true},
    [SUPPORT + "SupportAppQueue"]: {isPublic: () => true},
    [SUPPORT + "ServicePolicy"]: {fields: ["defaultCategoryId"], create: true, isPublic: (row) => !!row.defaultCategoryId &&
        !has(SUPPORT + "ServicePolicy", {organizationPartyId: row.organizationPartyId, defaultCategoryId: row.defaultCategoryId}), shows: (row) => !!row.defaultCategoryId},
    "mantle.request.RequestCategory": {fields: ["description"], isPublic: (row) => queuePublic(row.requestCategoryId)},
    "moqui.screen.form.DbForm": {fields: ["description"], isPublic: (row) => formPublic(row.formId)},
    "moqui.screen.form.DbFormField": {fields: ["title", "tooltip", "audienceEnumId"], create: true,
        isPublic: (row) => questionPublic(row, row.audienceEnumId)},
    "moqui.screen.form.DbFormFieldOption": {fields: ["text"], create: true, isPublic: optionPublic},
    [SUPPORT + "CaseStatusMapping"]: {fields: ["customerLabel"], create: true, isPublic: (row) => !!row.customerLabel &&
        !has(SUPPORT + "CaseStatusMapping", {statusId: row.statusId, customerLabel: row.customerLabel}), shows: (row) => !!row.customerLabel},
    // what a Marketing page shows: a form open to answer and its notice, an event's registration, and a list offered there; and
    // where a site's tracking link leads
    [PUBLICATION]: {fields: ["fromDate", "titleText", "introText", "completionMessage", "formId"], create: true,
        isPublic: (row) => !!row.fromDate && ["FppSurvey", "FppLead", "FppRegistration"].includes(row.purposeEnumId)},
    [LEAD_RULE]: {fields: ["noticeText"], create: true, isPublic: (row) => !has(LEAD_RULE, {recordId: row.recordId, noticeText: row.noticeText}) &&
        leadRuleShows(row), shows: (row) => leadRuleShows(row)},
    [REGISTRATION + "EventRegistrationOffer"]: {fields: ["statusId", "publicTitle", "publicDescription", "termsText", "cancellationTerms", "consentText"],
        create: true, isPublic: (row) => row.statusId === "EroPublished"},
    [REGISTRATION + "EventTicketType"]: {fields: ["ticketName"], create: true,
        isPublic: (row) => offerPublic({eventRegistrationOfferId: row.eventRegistrationOfferId})},
    [LIST_POLICY]: {fields: ["publicOffer", "evidenceText", "siteId"], create: true, isPublic: (row) => row.publicOffer === "Y"},
    "mantle.marketing.tracking.TrackingCode": {fields: ["redirectUrl", "safeUrl", "siteId"], create: true, isPublic: (row) => !!row.siteId},
    // the name of the organization a site is of, and of a carrier a checkout offers
    "mantle.party.Organization": {fields: ["organizationName"], isPublic: (row) => has("mantle.public.PublicSite", {ownerPartyId: row.partyId}) ||
        has("mantle.public.PublicSiteApp", {targetId: row.partyId}) || has(METHOD, {carrierPartyId: row.partyId})},
}
// An entity rule's refusal of a visitor's write (thrown, so that nothing is written whoever makes the write).
function guard(entityName, operation, value, original) {
    const rule = guarded[entityName]
    if (!rule || !visitor()) return
    const get = (name) => value.get(name) ?? original?.get(name)
    const isDelete = operation === "delete"
    if (rule.fields && !isDelete) {
        if (operation !== "update" && !(rule.create && operation === "create")) return
        const same = (name) => !value.isFieldSet(name) || String(value.get(name) ?? "") === String(original?.get(name) ?? "") ||
            (rule.generated && generated(value.get(name)))
        if (rule.fields.every(same)) return
    }
    const row = new Proxy({}, {get: (_, name) => get(String(name))})
    if ((isDelete && rule.shows || rule.isPublic)(row, original)) throw Object.assign(new Error(REFUSED), {moquiRefusal: true})
}

const repositoryPublic = (repositoryId) => !!repositoryId && !!ec.entity.getEntityDefinition("mantle.smithy.SmithyRepository") &&
    has("mantle.smithy.SmithyRepository", {repositoryId})
// A write to a repository the community shows: its commits, branches and merge requests.
function refuseRepository(repositoryId, mergeRequestId) {
    if (!visitor()) return
    const id = repositoryId || (mergeRequestId ? ec.entity.find("moqui.resource.GitMergeRequest").condition("mergeRequestId", mergeRequestId)
        .useCache(false).disableAuthz().one()?.repositoryId : null)
    if (repositoryPublic(id)) ec.message.addError(REFUSED)
}

// save#ServiceKnowledgeSource with the source it is of, and a save of a page: refused before anything is written.
function refuseSource(p) {
    const saved = p.serviceKnowledgeSourceId ? list(SOURCE, "serviceKnowledgeSourceId", p.serviceKnowledgeSourceId)[0] : null
    if (sourcePublic(saved) || sourcePublic({audienceEnumId: p.audienceEnumId, wikiSpaceId: p.wikiSpaceId})) refuse()
}
function refuseArticle(p) {
    if (articlePlaces(p).some(pagePublic)) refuse()
}
// Each place that a wiki service may find its page at (WikiServices.xml: get#WikiPageReference, get#WikiPageAttachment): the page of
// the id, the path in the space, a path that begins with a space's or a page's id, and the page an alias stands for; and where a save
// puts it. The empty path is the space's own page.
function articlePlaces(p) {
    const {normalPath} = ec.resource.script("component://framework/service/org/moqui/resource/WikiPageName.js")
    const places = []
    const add = (wikiSpaceId, path) => wikiSpaceId && places.push({wikiSpaceId, pagePath: normalPath(path)})
    const addPage = (page) => page && add(page.wikiSpaceId, page.pagePath)
    const page = pageOf(p.wikiPageId), wikiSpaceId = page?.wikiSpaceId || p.wikiSpaceId
    addPage(page)
    add(wikiSpaceId, p.pagePath)
    const parts = normalPath(p.pagePath).split("/")
    const within = parts[0] && has("moqui.resource.wiki.WikiSpace", {wikiSpaceId: parts[0]}) ? parts.shift() : wikiSpaceId
    add(within, parts.join("/"))
    addPage(pageOf(parts[0]))
    for (const alias of list("moqui.resource.wiki.WikiPageAlias", "aliasPath", parts.join("/")))
        if (alias.wikiSpaceId === within) addPage(pageOf(alias.wikiPageId))
    if (p.pageName) {
        const own = (name) => name && name !== wikiSpaceId ? name : ""
        add(wikiSpaceId, [p.parentWikiPageId ? pageOf(p.parentWikiPageId)?.pagePath : own(p.parentPath), own(p.pageName)].filter(Boolean).join("/"))
    }
    return places
}

;({post, shown, generated, seedOf, newSeed, generate, refuse, guard, guarded, refuseRepository, refuseSource, refuseArticle, REFUSED})
