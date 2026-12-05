/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */

// The HEMP process as Dev AIDE's menu (plans/Dev-HEMP.md §4, §6): its phases in the book's order, each with the
// high-level activity chapter 2 gives it, who does it, its chapter of the book and its artifacts; and the Overview's
// groups, the artifact diagram's in the process's order. An artifact's path is its screen under /qapps/dev, empty while
// Dev AIDE has none; an artifact the diagram does not draw is left off the Overview. It holds no state and writes nothing.

const DEV = "/qapps/dev/"
const BOOK = DEV + "Book/"

// An artifact is [name, role that makes it, what it is, its path under /qapps/dev or "", whether the Overview lists it].
const PHASES = [
    {
        key: "Requirements",
        title: "Requirements",
        activity: "Business Analyst and Expert User gather and document requirements.",
        who:
            "Business Analyst, with Expert User describing the business activities; users representing an actor for " +
            "experience stories, and Expert User or other stakeholders for the business case.",
        book: "Gathering-Requirements.md",
        artifacts: [
            [
                "Process Story",
                "Business Analyst",
                "The activities of a business process, each a sentence naming its actor and action, in the order they happen; a summary story links its high-level activities to detailed stories.",
                "",
                true
            ],
            [
                "Actor Definition",
                "Business Analyst",
                "The nature of an actor (a person, an organization, a system) with its primary roles and responsibilities.",
                "",
                true
            ],
            [
                "Requirement Statement",
                "Business Analyst",
                "A business rule or objective that is not an activity and cannot be carried by the activities of the story.",
                "",
                true
            ],
            [
                "Idea to Incorporate",
                "Business Analyst",
                "A high-level idea held until each activity it concerns carries it.",
                "",
                false
            ],
            [
                "Experience Story",
                "Business Analyst",
                "A narrative of the process from one actor's view, written with users who act as that actor.",
                "",
                true
            ],
            [
                "Business Case",
                "Expert User",
                "The organization's objectives and their effect on revenue and expenses, which the story's activities are reviewed against.",
                "",
                true
            ]
        ]
    },
    {
        key: "ExistingSystem",
        title: "Existing System",
        activity: "Business Analyst documents overlaps and gaps with an existing system.",
        who: "Business Analyst. Here the existing system is the upstream components the site component extends.",
        book: "Building-on-Existing-Systems.md",
        artifacts: [
            [
                "Overlap Description",
                "Business Analyst",
                "How an activity of the story is done in the existing system: its screens and services.",
                "",
                true
            ],
            [
                "Gap Description",
                "Business Analyst",
                "An activity the existing system does not support, with what it covers in part, for design and implementation.",
                "",
                true
            ]
        ]
    },
    {
        key: "UiDesign",
        title: "User Interface Design",
        activity: "UI Designer designs screens and reports.",
        who: "UI Designer; Business Analyst reviews the designs, and both walk through them with Expert User by role playing.",
        book: "User-Interface-Design.md",
        artifacts: [
            [
                "Screen Outline",
                "UI Designer",
                "The contents of a screen or report in words, mirroring its visual structure, with the activities it supports.",
                "",
                true
            ],
            [
                "Functional Wireframe",
                "UI Designer",
                "The layout of a screen: a prototype screen with sample data made from its outline, or an image drawn elsewhere.",
                "",
                true
            ],
            [
                "Screen Flow Diagram",
                "UI Designer",
                "The transitions between the screens of an application, drawn from the outlines.",
                "",
                true
            ],
            [
                "Graphic Design",
                "UI Designer",
                "The look of the screens: colours, type, images and the style they follow.",
                "",
                true
            ]
        ]
    },
    {
        key: "TechnicalDesign",
        title: "Technical Design",
        activity: "System Architect models data and defines system interfaces.",
        who: "System Architect.",
        book: "Technical-Design.md",
        artifacts: [
            [
                "Data Statement",
                "System Architect",
                "A sentence about data an activity records or reviews, the bridge from the requirements to the data model.",
                "",
                true
            ],
            [
                "Data Model",
                "System Architect",
                "The entities with their fields and relationships, and the site's extensions of upstream ones.",
                "TechnicalDesign/DataModel",
                true
            ],
            [
                "Data Mapping",
                "System Architect",
                "Each field of a screen outline or a system interface mapped to a field of the data model.",
                "",
                true
            ],
            [
                "Initial Data",
                "System Architect",
                "The data a system starts with, and test data that shows how the data is structured.",
                "TechnicalDesign/InitialData",
                true
            ],
            [
                "Process Outline",
                "System Architect",
                "An automated process in pseudo code, with what triggers it: a time or a user's action.",
                "",
                true
            ],
            [
                "System Interface",
                "System Architect",
                "An interaction with another system (a web service, a file drop, an API call) with its fields mapped to the data model.",
                "",
                true
            ]
        ]
    },
    {
        key: "Implementation",
        title: "Implementation",
        activity: "Software Developer implements user and system interface designs.",
        who: "Software Developer, who reads the process story for the context of what is built.",
        book: "Implementation.md#software-development",
        artifacts: [
            [
                "Screen",
                "Software Developer",
                "A screen built from its outline and wireframe, in the screen builder or as XML.",
                "Implementation/Screens",
                true
            ],
            [
                "Service & API",
                "Software Developer",
                "The services and REST API that process user input, prepare data and implement the system interfaces.",
                "Implementation/Services",
                true
            ],
            [
                "ECA Rule",
                "Software Developer",
                "A rule that runs when a service is called or an entity changes: Dev AIDE's, not the book's.",
                "Implementation/Rules",
                false
            ],
            [
                "Customization",
                "Software Developer",
                "What the site component extends of the upstream components, and whether each extension still applies.",
                "Implementation/Customizations",
                false
            ]
        ]
    },
    {
        key: "Review",
        title: "Review",
        activity: "System Architect, UI Designer, Business Analyst, and Expert User review implementation.",
        who:
            "System Architect against the data mapping and the technical designs, UI Designer against the outlines and " +
            "wireframes, Business Analyst by performing the story's activities, Expert User for acceptance, and QA " +
            "Technician when there is one.",
        book: "Implementation.md#quality-assurance",
        artifacts: [
            [
                "Implementation Review",
                "Business Analyst",
                "The record of the review: for each activity whether it is functionally supported, and its acceptance.",
                "",
                false
            ],
            [
                "High Level Test Scenario",
                "Business Analyst",
                "An end-to-end test that follows the process story through its actors and their actions.",
                "",
                true
            ],
            [
                "Low Level (Task) Test Scenario",
                "System Architect",
                "A test of one task from its designs: a component's specs.",
                "",
                true
            ]
        ]
    }
]

// The diagram's Business Implementation group, which no phase of the menu has.
const BUSINESS_IMPLEMENTATION = {
    key: "",
    title: "Business Implementation",
    book: "Implementation.md#business-implementation",
    artifacts: [
        ["End User Documentation", "UI Designer", "How the users of the system do their activities with it.", "", true],
        [
            "Deployment and Migration Plan",
            "System Architect",
            "How the system goes into use: the deployment, and the data moved from the systems it replaces.",
            "",
            true
        ]
    ]
}

function rowOf([name, role, text, path]) {
    return {name, role, text, url: path ? DEV + path : ""}
}

// A phase by its key (Requirements, ExistingSystem, ...), with its artifacts as rows and its links; null for another key.
function phase(key) {
    const found = PHASES.find(item => item.key === key)
    if (!found) return null
    return {
        key: found.key,
        title: found.title,
        activity: found.activity,
        who: found.who,
        book: found.book,
        bookUrl: BOOK + found.book,
        url: DEV + found.key,
        artifacts: found.artifacts.map(rowOf)
    }
}

// The Overview's groups in the process's order, each with the artifacts the diagram draws.
function groups() {
    return PHASES.concat([BUSINESS_IMPLEMENTATION]).map(group => ({
        key: group.key,
        title: group.title,
        url: group.key ? DEV + group.key : "",
        bookUrl: BOOK + group.book,
        artifacts: group.artifacts.filter(artifact => artifact[4]).map(rowOf)
    }))
}

;({PHASES, BUSINESS_IMPLEMENTATION, phase, groups})
