/*
This software is in the public domain under CC0 1.0 Universal plus a
Grant of Patent License.

To the extent possible under law, the author(s) have dedicated all
copyright and related and neighboring rights to this software to the
public domain worldwide. This software is distributed without any
warranty.

You should have received a copy of the CC0 Public Domain Dedication
along with this software (see the LICENSE.md file). If not, see
<http://creativecommons.org/publicdomain/zero/1.0/>.
*/
// What the room of the Example yard says (docs/Mods.md of mr-three, "Readings"). Only mr-three reads this file, by the name of the app in lower case, so it
// needs nothing of mr-three itself: it is an object, and the service of the source does the counting (service/example/YardServices.xml).

// each source of the room, with the page that guards it and its readings: the key is what the layout and the words below call one by
const sources = {
    "exampleyard.room.open": {screen: "exampleYard/Work", readings: [{key: "open", kind: "stack"}]}
}
// what a reading is called, and its sentence for none, for one and for many. The texts are translated as every text of the framework is
const words = {
    open: ["On the bench", "No example is open", "1 example is open", "${count} examples are open"]
}
// who stands there: what their card says, and the pages of the app they know
const characters = {
    "folding-rule": {text: "It measures what is on the bench, and saws nothing.", pages: ["Work"]}
}

;({sources, words, characters})
