-- PostgreSQL. Run offline in a transaction against pre-M2 Mantle, before enabling new readers.
-- Preserve any explicit audience. Unknowns stay internal. Review codes identify rows to reconcile.
ALTER TABLE communication_event ADD COLUMN IF NOT EXISTS audience_enum_id varchar(40),
    ADD COLUMN IF NOT EXISTS audience_review_code varchar(63);
ALTER TABLE work_effort_update ADD COLUMN IF NOT EXISTS audience_enum_id varchar(40);
WITH events AS (
    SELECT communication_event_id AS id, communication_event_type_id AS kind, status_id,
        root_comm_event_id, from_party_id, to_party_id
    FROM communication_event WHERE nullif(audience_enum_id,'') IS NULL
), links AS (
    SELECT id, id AS event FROM events UNION SELECT id, root_comm_event_id FROM events WHERE root_comm_event_id IS NOT NULL
), participants AS (
    SELECT id, from_party_id AS party FROM events UNION SELECT id, to_party_id FROM events
    UNION SELECT id, party_id FROM events JOIN communication_event_party ON communication_event_id=id
), request_links AS (
    SELECT id, request_id FROM links JOIN request_comm_event ON communication_event_id=event
    UNION SELECT id, record_id FROM links JOIN communication_event_record ON communication_event_id=event
        WHERE record_entity_name='mantle.request.Request'
), requests AS (
    SELECT id, request_type_enum_id AS kind, root_work_effort_id AS project,
        EXISTS (SELECT FROM case_profile c WHERE c.request_id=l.request_id) AS profiled
    FROM request_links l LEFT JOIN request USING(request_id)
), work_links AS (
    SELECT id, work_effort_id FROM links JOIN work_effort_comm_event ON communication_event_id=event
    UNION SELECT id, work_effort_id FROM links JOIN work_effort_update ON communication_event_id=event
    UNION SELECT id, project FROM requests WHERE project IS NOT NULL
    UNION SELECT id, record_id FROM links JOIN communication_event_record ON communication_event_id=event
        WHERE record_entity_name='mantle.work.effort.WorkEffort'
), projects AS (
    SELECT id, coalesce(w.root_work_effort_id,w.work_effort_id) AS project
    FROM work_links LEFT JOIN work_effort w USING(work_effort_id)
), contacts AS (
    SELECT id, party FROM participants UNION SELECT id, to_party_id FROM participants
    JOIN party_relationship ON from_party_id=party
    WHERE relationship_type_enum_id IN ('PrtContact','PrtEmployee','PrtRepresentative')
        AND (from_date IS NULL OR from_date<=CURRENT_TIMESTAMP) AND (thru_date IS NULL OR thru_date>CURRENT_TIMESTAMP)
), clients AS (
    SELECT DISTINCT id, work_effort_id AS project FROM contacts JOIN work_effort_party ON party_id=party
    WHERE role_type_id IN ('Customer','CustomerBillTo','ClientManager','ClientBilling')
      AND (from_date IS NULL OR from_date<=CURRENT_TIMESTAMP) AND (thru_date IS NULL OR thru_date>CURRENT_TIMESTAMP)
), flags AS (
    SELECT e.*,
      EXISTS (SELECT FROM requests r WHERE r.id=e.id AND (r.profiled OR r.kind='RqtHrCase' OR r.kind IS NULL)) AS on_case,
      EXISTS (SELECT FROM projects p WHERE p.id=e.id) AS on_project,
      EXISTS (SELECT FROM requests r WHERE r.id=e.id AND (r.kind='RqtHrCase' OR r.kind IS NULL))
        OR EXISTS (SELECT FROM communication_event_purpose WHERE communication_event_id=e.id AND purpose_enum_id='CpServiceInternal') AS private,
      NOT EXISTS (SELECT FROM projects p LEFT JOIN clients c USING(id,project) WHERE p.id=e.id AND c.id IS NULL) AS client,
      EXISTS (SELECT FROM participants p JOIN party_role ON party_id=party WHERE p.id=e.id
        AND role_type_id IN ('Customer','Supplier','Vendor','ClientManager','ClientBilling','SupplierAgent','CustCompany','CustPerson')
        AND NOT EXISTS (SELECT FROM party_role WHERE party_id=p.party AND role_type_id IN ('OrgInternal','Employee'))) AS outside,
      (SELECT bool_and(client_visible IS NOT DISTINCT FROM 'Y') FROM work_effort_update WHERE communication_event_id=e.id) AS posted
    FROM events e
), decisions AS (
    SELECT id, kind, status_id, on_case, on_project, private,
      CASE WHEN private OR coalesce(kind,'') IN ('','Comment') THEN false
        WHEN on_case AND kind IN ('Message','StatusUpdate') THEN false
        WHEN on_project AND status_id='CeCancelled' THEN false
        WHEN on_project AND kind='StatusUpdate' THEN posted IS TRUE
        WHEN on_project THEN client
        WHEN on_case THEN true
        ELSE outside AND kind<>'StatusUpdate' END AS visible
    FROM flags
)
UPDATE communication_event e SET audience_enum_id=CASE WHEN d.visible THEN 'RecExternal' ELSE 'RecInternal' END,
    -- the review codes of Request.md "The audience on existing events", as the notes importer writes them (notes.rs)
    audience_review_code=CASE WHEN d.on_case AND d.on_project THEN 'shared'
        WHEN d.visible OR d.private THEN NULL
        WHEN d.on_case THEN CASE WHEN coalesce(d.kind,'')='' THEN 'case' END
        WHEN d.on_project THEN CASE WHEN d.status_id='CeCancelled' OR coalesce(d.kind,'')<>'Comment' THEN 'project' END
        ELSE 'participants' END
FROM decisions d WHERE e.communication_event_id=d.id;
UPDATE work_effort_update u SET audience_enum_id=coalesce(
    (SELECT audience_enum_id FROM communication_event WHERE communication_event_id=u.communication_event_id),'RecInternal')
WHERE nullif(u.audience_enum_id,'') IS NULL;
SELECT communication_event_id, audience_review_code FROM communication_event
    WHERE audience_review_code IS NOT NULL ORDER BY communication_event_id;
