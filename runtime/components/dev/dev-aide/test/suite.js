// The specs that read the artifact index or a component's HEMP set run in one worker, one after another. A server reads and
// hashes every component's files at its first use of the index, some seconds with the add-on components, and each worker is a
// server of its own: spread over four they paid for that four times. ArtifactIndex, whose first feature is that build, is first.
// A new spec that reads the index goes in here.
suite(["ArtifactIndex", "ArtifactBrowser", "ArtifactDocs", "EntityEditTui", "EntityModeler", "ServiceEditTui", "ServiceWriter",
    "HempArtifacts", "HempBoards", "HempIndex", "HempOps", "HempPlace", "SpecResults", "WorkspaceReader", "WorkspaceTui"])
