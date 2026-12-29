// A live question to the Folding Rule, the specialist that the example mod brings (mod/example-yard/cast): it answers from the two screens of its brief and
// changes nothing. The answer is read by a person: no check here says whether it is good.
//   moqui test example --agents --spec folding-rule --llm-profile claude-sonnet
agentSpec({
    agent: "example-folding-rule",
    surface: "drawer",
    user: "john.doe",
    tasks: [
        {
            name: "what is open",
            start: {path: "/apps/village/Room", parameters: {house: "exampleyard"}},
            say: "How many examples are still open, and how do I mark one of them as complete?",
            expect: {
                called: [{tool: "screen"}],
                noWrite: true,
                noInvented: true,
                maxToolCalls: 6
            }
        }
    ]
})
