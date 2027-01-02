# Prompt changelog

The system prompt, the tool specs and the other fixed lines the model reads, with their sizes
and hashes, newest entry first. A change to any of them changes what the model
does, so each change gets a new entry that says what changed and why. Old entries are never
edited: they record what earlier sessions sent. A test checks that the top entry matches the
texts in the code, so a changed text fails the check until the changelog has its row.

The wording of tool results, such as the exit code headline and the edit tool's errors, is not
listed here yet.

Bytes and hashes are exact. Tokens depend on the model, so they are filled in for each model a
live check measured.

## 2027-01-02, stand-ins for credentials, system prompt version 2

A command now gets a stand-in for a credential, and only one that the user hands over gets to it
itself. The prompt says what a stand-in is good for, how long it lasts and how to name a server. A
result says when a program did not accept the certificate by which Halter fills in a credential. The
reviewer reads "itself" behind a credential that the command would get as it is.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Lines naming the credentials with stand-ins | 423 | not measured yet | 1c64716f25f93bd70299b4a735d6e8ba96e399dc981e74676984578b6ef16cbd |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Spec of the tool that installs a program | 548 | not measured yet | 3c706cef8c6e231870b368d915c03ea30f3b6f40136ad28563450fdaa308476c |
| Refusal of an install with nobody to ask | 194 | not measured yet | 7259f5aa1d182966607ac04511cd3666f5864e2ecbb251e71229090c5f40b119 |
| Spec of the tool that runs a command outside | 694 | not measured yet | eb2e2394b4e2ac5825d0440d1f564aeb14749ccb441847d4b30dc3d7e341ed85 |
| Refusal of a command outside that did not fail before | 237 | not measured yet | cb204f678971434c5d6a13a211cd9221dd379875cbcb8d318783a632a06c17d5 |
| Refusal of a command outside that can't be read | 191 | not measured yet | da6d18f83a955e93378b70c4900e63f01d048e9198bd500ebb10ba4bd221b257 |
| Refusal of a command outside in another mode | 169 | not measured yet | 56957a4252c0cde4593443acb3ccd3f6f4d6041387a68aea600c220cd168134f |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential the user kept back | 179 | not measured yet | 5de0743e97d16f9bfa3cbce7a3eba45cb271a8740db1b63be08f1021795ea304 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal of a credential with no server | 294 | not measured yet | 59c49582fd919a7f40dd7e0bf6ca56f17c516e3eb2a1c9fe510706e61e4f3235 |
| Refusal of another server for a credential | 251 | not measured yet | 558fc0c819ebda3e05769b1ca55a10425233a9fa76e3cbafc1ef1dc379c261b8 |
| Refusal of a server that only the model named | 328 | not measured yet | a6756d7d693b66e7918faa94810503bf8ed78a91c46b73ca494520a35384e81e |
| Line for a certificate that a program turned down | 448 | not measured yet | 34920051414b0dc76e431589eb37e4f6db69d9e513bde702894b0e31b1c6e34b |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1989 | not measured yet | 16211be6da05bf6adc19e8c4864f96f443e58f142ab8d0ae6be75c6a5576a2b7 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1493 | not measured yet | d84f163def79ff1fd28f9e5cb355299b922af28d0da7ceaf8872b757d7bd650b |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |
| Line under a list that the task names, for its title | 146 | not measured yet | 1afbfab1fec80fb8f07ce3a1e9ecd23b6967aaca795838904e1b27a1fc240829 |

## 2027-01-02, servers of a credential, system prompt version 2

A credential that a command gets only a stand-in for goes to named servers
alone. Three refusals are new: one when nobody has named a server, one when the call names another
than the credential has, and one when only the model named the server and nobody would be asked about
it.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Spec of the tool that installs a program | 548 | not measured yet | 3c706cef8c6e231870b368d915c03ea30f3b6f40136ad28563450fdaa308476c |
| Refusal of an install with nobody to ask | 194 | not measured yet | 7259f5aa1d182966607ac04511cd3666f5864e2ecbb251e71229090c5f40b119 |
| Spec of the tool that runs a command outside | 694 | not measured yet | eb2e2394b4e2ac5825d0440d1f564aeb14749ccb441847d4b30dc3d7e341ed85 |
| Refusal of a command outside that did not fail before | 237 | not measured yet | cb204f678971434c5d6a13a211cd9221dd379875cbcb8d318783a632a06c17d5 |
| Refusal of a command outside that can't be read | 191 | not measured yet | da6d18f83a955e93378b70c4900e63f01d048e9198bd500ebb10ba4bd221b257 |
| Refusal of a command outside in another mode | 169 | not measured yet | 56957a4252c0cde4593443acb3ccd3f6f4d6041387a68aea600c220cd168134f |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential the user kept back | 179 | not measured yet | 5de0743e97d16f9bfa3cbce7a3eba45cb271a8740db1b63be08f1021795ea304 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal of a credential with no server | 294 | not measured yet | 59c49582fd919a7f40dd7e0bf6ca56f17c516e3eb2a1c9fe510706e61e4f3235 |
| Refusal of another server for a credential | 251 | not measured yet | 558fc0c819ebda3e05769b1ca55a10425233a9fa76e3cbafc1ef1dc379c261b8 |
| Refusal of a server that only the model named | 328 | not measured yet | a6756d7d693b66e7918faa94810503bf8ed78a91c46b73ca494520a35384e81e |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1989 | not measured yet | 16211be6da05bf6adc19e8c4864f96f443e58f142ab8d0ae6be75c6a5576a2b7 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |
| Line under a list that the task names, for its title | 146 | not measured yet | 1afbfab1fec80fb8f07ce3a1e9ecd23b6967aaca795838904e1b27a1fc240829 |

## 2027-01-01, commands outside the sandbox in bypass, system prompt version 2

A session in the mode `bypass` has a tool that runs a command again outside the sandbox after it failed inside. Its spec, its three refusals and the phrase of its finding are new.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Spec of the tool that installs a program | 548 | not measured yet | 3c706cef8c6e231870b368d915c03ea30f3b6f40136ad28563450fdaa308476c |
| Refusal of an install with nobody to ask | 194 | not measured yet | 7259f5aa1d182966607ac04511cd3666f5864e2ecbb251e71229090c5f40b119 |
| Spec of the tool that runs a command outside | 694 | not measured yet | eb2e2394b4e2ac5825d0440d1f564aeb14749ccb441847d4b30dc3d7e341ed85 |
| Refusal of a command outside that did not fail before | 237 | not measured yet | cb204f678971434c5d6a13a211cd9221dd379875cbcb8d318783a632a06c17d5 |
| Refusal of a command outside that can't be read | 191 | not measured yet | da6d18f83a955e93378b70c4900e63f01d048e9198bd500ebb10ba4bd221b257 |
| Refusal of a command outside in another mode | 169 | not measured yet | 56957a4252c0cde4593443acb3ccd3f6f4d6041387a68aea600c220cd168134f |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential the user kept back | 179 | not measured yet | 5de0743e97d16f9bfa3cbce7a3eba45cb271a8740db1b63be08f1021795ea304 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1989 | not measured yet | 16211be6da05bf6adc19e8c4864f96f443e58f142ab8d0ae6be75c6a5576a2b7 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |
| Line under a list that the task names, for its title | 146 | not measured yet | 1afbfab1fec80fb8f07ce3a1e9ecd23b6967aaca795838904e1b27a1fc240829 |

## 2027-01-01, a credential the user kept back, system prompt version 2

In the mode `allow` the user is asked about the first use of each credential. After a no, a command that needs it is refused with this new line until the user writes again.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Spec of the tool that installs a program | 548 | not measured yet | 3c706cef8c6e231870b368d915c03ea30f3b6f40136ad28563450fdaa308476c |
| Refusal of an install with nobody to ask | 194 | not measured yet | 7259f5aa1d182966607ac04511cd3666f5864e2ecbb251e71229090c5f40b119 |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential the user kept back | 179 | not measured yet | 5de0743e97d16f9bfa3cbce7a3eba45cb271a8740db1b63be08f1021795ea304 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1949 | not measured yet | 76af20f3660f2e7990060fceefaa40bb43cdbf74cf0f7e81a1310ea1838b7946 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |
| Line under a list that the task names, for its title | 146 | not measured yet | 1afbfab1fec80fb8f07ce3a1e9ecd23b6967aaca795838904e1b27a1fc240829 |

## 2027-01-01, installing a program, system prompt version 2

On Linux with Homebrew, a session has a tool that installs one program after the user's yes. Its spec and the refusal for a session with nobody to ask are new.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Spec of the tool that installs a program | 548 | not measured yet | 3c706cef8c6e231870b368d915c03ea30f3b6f40136ad28563450fdaa308476c |
| Refusal of an install with nobody to ask | 194 | not measured yet | 7259f5aa1d182966607ac04511cd3666f5864e2ecbb251e71229090c5f40b119 |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1949 | not measured yet | 76af20f3660f2e7990060fceefaa40bb43cdbf74cf0f7e81a1310ea1838b7946 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |
| Line under a list that the task names, for its title | 146 | not measured yet | 1afbfab1fec80fb8f07ce3a1e9ecd23b6967aaca795838904e1b27a1fc240829 |

## 2027-01-01, the list that the task names for its titles, system prompt version 2

When the user names a file with checkboxes, the small call for a title gets its items, so that a
title can use the words of the list. The conversation of the model that does the work stays as it
was. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1903 | not measured yet | 760c31a113a7a4acab95f824a2fe4d8ff4109db1b2f6de25282d63d8209d9aae |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |
| Line under a list that the task names, for its title | 146 | not measured yet | 1afbfab1fec80fb8f07ce3a1e9ecd23b6967aaca795838904e1b27a1fc240829 |

## 2027-01-01, pushing a branch, system prompt version 2

A new tool, `push`, has Halter push one branch to GitHub, and a line says that nobody can be asked about it. A session has it only when GitHub is connected for the project. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that pushes a branch | 768 | not measured yet | dd37966de47c3db512c4cbb74ac2053b24f9cab27938b25f0e0e06d9a103cc9d |
| Refusal of a push with nobody to ask | 180 | not measured yet | 4bd58d389a0059f9baafd7e36331bc0d9a1e052ad333fb1fcb50ecbd03daaae6 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1903 | not measured yet | 760c31a113a7a4acab95f824a2fe4d8ff4109db1b2f6de25282d63d8209d9aae |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |

## 2027-01-01, opening a folder to commands, system prompt version 2

The result of a command that could not write in a folder outside the project says what the user
answered about that folder, that Halter could not open it, or that Halter asks only while no job
runs. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1799 | not measured yet | 5eb97d063bf0fbdd230a9638402e4e4994fd8d5990bb5972ae8e2771e469de77 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a folder the user opened | 113 | not measured yet | 27a3cbd034ee52307cd71cd49cf11a50a4965f80db9eb166b3a640434bc82672 |
| Line naming a folder the user opened that Halter can't open | 178 | not measured yet | b3718b612ced58b03a63185d219bcd27cf8d64ee0dae42bfe60f263e025dc968 |
| Line naming a folder the user kept closed before | 102 | not measured yet | 669e1f0f2ffeb7c3f9ea16178ea54d8bdff11ed64a441fa0b18cc9e1dc1ffb20 |
| Line naming a folder nobody is asked about while a job runs | 70 | not measured yet | b50cb86a1db42fec7cb653266c0046125b526b362483b3637848b14b3070c0c2 |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |

## 2027-01-01, small apps in a locked frame, system prompt version 2

`show` takes an HTML file with a script too, for something with controls. Its description says that
one file has to hold all of it, what fails in its frame, and that the user opens it, so the model does
not link to a library, keep anything in the browser's storage or say that the app is open. The other
texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 974 | not measured yet | 7ef7bcf1254dc1ba7e85501fbd1baa10b01d18c521c6b3cc0239d473a09d5107 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1799 | not measured yet | 5eb97d063bf0fbdd230a9638402e4e4994fd8d5990bb5972ae8e2771e469de77 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |

## 2027-01-01, copying a file out, system prompt version 2

A session at the terminal or in an editor has a tool that copies one finished file out of the project
once the user said yes. The line for a file outside the writable folders names it. The gate has a
phrase for the question. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 721 | not measured yet | 604eccf17f81461fb332703a7c0acd1e79b8e094dd3b323b29123701e3103c33 |
| Spec of the tool that copies a file out | 538 | not measured yet | 6df0b69591c103c500b2ec6e19727af54a35633d8ba06e9c9722b0dfb79d5324 |
| Refusal of a copy with nobody to ask | 209 | not measured yet | dd3d36142ebd4546e0e862d82d7056734e238982d9912e7e1e6999c58e311df4 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1799 | not measured yet | 5eb97d063bf0fbdd230a9638402e4e4994fd8d5990bb5972ae8e2771e469de77 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a file outside the writable folders | 255 | not measured yet | da54ae023f6f0d7d75a52eef71202e81f2060124b7959d8b1b9f807580d54702 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |

## 2027-01-01, a title for each part of the work, system prompt version 2

On a screen, a small call beside the work gives each part of it a title. It is a request of its
own, and the conversation of the model that does the work stays as it was. The other texts are
unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 721 | not measured yet | 604eccf17f81461fb332703a7c0acd1e79b8e094dd3b323b29123701e3103c33 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a file outside the writable folders | 192 | not measured yet | eedc667e8ac3dd1e471e2fb27d6ee52851d6305a699b3621b5fdd269c018daf0 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |
| Instructions for the title of a part | 1474 | not measured yet | 7d58b2204676ce29795271650ff1d5644c51c5037c121f5fd5069e12e147d3ce |

## 2026-12-31, a no lasts the session, system prompt version 2

A host that the user refused is not asked about again in the session, and neither is a call that they
refused, until they write again. Two texts tell the model why nobody was asked. The other texts are
unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 721 | not measured yet | 604eccf17f81461fb332703a7c0acd1e79b8e094dd3b323b29123701e3103c33 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal of a call the user refused before | 186 | not measured yet | 46ced857a2caf0aab4c75447fd5e79d5f09c8f2c00b0b3a5a0e2d0ffbb29699d |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming hosts the user refused before | 188 | not measured yet | a20715382ff29ea805572ce19bcdbc16afb6a943e1b8decd5113647e73c5c88a |
| Line naming a file outside the writable folders | 192 | not measured yet | eedc667e8ac3dd1e471e2fb27d6ee52851d6305a699b3621b5fdd269c018daf0 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-31, documents shown as pages, system prompt version 2

A session at the terminal in the `os` setting gets the tool `show`, which brings a Markdown file
before the user as a page in the browser. Its description says when to use it, where a new file goes
and how a chart or a table reads a CSV, so the model does not copy numbers. No other session gets it.
The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that shows a page to the user | 721 | not measured yet | 604eccf17f81461fb332703a7c0acd1e79b8e094dd3b323b29123701e3103c33 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming a file outside the writable folders | 192 | not measured yet | eedc667e8ac3dd1e471e2fb27d6ee52851d6305a699b3621b5fdd269c018daf0 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-31, the choices to check, system prompt version 2

The last message ends with up to three lines about what the task left open, so the user knows which
choices to look at. In 15 of 80 failed sessions one of them named what was wrong, as
`experiments/2026-12-31-choices-in-the-last-message/notes.md` reports. The sentence about
another ending was not part of that test. It is there for a user or a script that reads a fixed last
line. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 941 | not measured yet | f5c029c16f58657a723e21c3d7727e51c782ff6f5a187296269a506942babb87 |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming a file outside the writable folders | 192 | not measured yet | eedc667e8ac3dd1e471e2fb27d6ee52851d6305a699b3621b5fdd269c018daf0 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-31, files the sandbox blocked, system prompt version 1

A command's result says so when an error in its output names a file that the sandbox closes. Before,
the model saw only an error such as "Operation not permitted" and had to guess the cause. Four lines
are new, and the other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line naming a file outside the writable folders | 192 | not measured yet | eedc667e8ac3dd1e471e2fb27d6ee52851d6305a699b3621b5fdd269c018daf0 |
| Line naming a read-only file | 94 | not measured yet | 803fb7a1022ddc0c837f238c2dff279ac36fbfc355e9a45b0503942fae65f53c |
| Line naming a hidden file | 97 | not measured yet | 3153cada77d078eee5deb4cdeecfc80b7bdf28800a04ef4d0e86afc50c83dea6 |
| Line for an error that may be the sandbox's | 132 | not measured yet | 5fba1dd79e61368e073fee19d84ab1e95ce552e87c1d99c1dec07071ae50d5b7 |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-28, credit in commits and pull requests, system prompt version 1

A session that can change its workspace is told to name Halter as a co-author of its commits and to
end a pull request's description with a line about it, so GitHub shows what Halter took part in.
`credit = false` in the policy leaves the paragraph out. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Paragraph about crediting Halter | 313 | not measured yet | 5991aaba535b24f94ea437ceaf82fa68b0eb99076a6f56b045d8e265b65e0106 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-28, history lost for good, system prompt version 1

A command that would rewrite or delete the history of the project's Git repository gets a question,
since no rewind brings that back. The question, its refusal and the reviewer's steps have a new line
for it. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1762 | not measured yet | bdb4b92de7650ca5c936ee77811c5793079579cc489eefa012035b4f6e2a9605 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1486 | not measured yet | 2a67018a200f9e79f333a7b56012e8dc1e49a641ea88caa72ad73cd2d490bb59 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-28, success marked in a digest, system prompt version 1

Each call that worked now says so in a digest's list: `→ exit 0` after a command and `→ ok` after
another call. A call about a background job gets the job's exit code instead, once there is one.
Only failures had an ending before, and a model asked about its earlier work often could not tell
that a call had worked. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1084 | not measured yet | 4afb35667db7c9621e59e8f5dc2d1ea03518683206d46590e4d1636c848d5f3f |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-28, the messages after an empty reply and a typed call, system prompt version 1

A reply with nothing in it, or one that ends with a tool call written as text, no longer ends the
work. The model is told what was wrong with the reply and is asked to go on. These messages and the
one after a cut-off reply come at most twice in a row together. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after an empty reply | 145 | not measured yet | 3fe307a2eccc6b0af8eba926b27097c782f9efadb813b96aaf88c777d979cef9 |
| Message after a call written as text | 165 | not measured yet | 4f3366feef720c495c7728ffab3957a6c7e708f84dd035ae7df09b1dc50927af |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-27, the message after a cut-off reply, system prompt version 1

A reply that is cut off at the output limit no longer ends the work at once. The model is told
that none of the reply was kept and is asked to go on, at most twice in a row. The other texts are
unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a reply that was cut off | 188 | not measured yet | c97ac6df95a5ee7eac26f5ccbc804c3ba0cf6fa10264023769f9e9b79ad60ee9 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-26, the explorer named, system prompt version 1

The prompt of a session that starts with an explorer names it beside the shell and the edit tool,
and says that there are more tools only when there are others. A session that is given an explorer
later has the same line about it at the end of its prompt. The tool's spec says when it is welcome
and gives two examples, since no session asked an explorer in
2026-12-26-twenty-questions-with-an-explorer. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 703 | not measured yet | b17f915e8213af3696bb7a7897a8f2a9fda79e7975f133371b89c1d7f45090de |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Lines about the explorer | 77 | not measured yet | 40cb9a4d737d24cb58afc685e204dcfd283078f83e8678555687843e671d0c5b |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-24, the advisor, system prompt version 1

The policy file can name a stronger model that the model of a session at the terminal asks with the
tool `ask_advisor`. The spec says when to ask and that a question costs far more than a step of its
own. The instructions tell the advisor to answer first and to say what is a guess. A line reminds
the model of the tool when the user's check has failed twice, which is the moment another try alone
is least likely to help. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 591 | not measured yet | 2f1a1e3e2718bc6f609c1e8e67d5f56ec554a96c5e3e4b4062515e3986cc75a3 |
| Spec of the tool that asks the advisor | 662 | not measured yet | 0209f642237b0b618a189425f6acc0e6ac8aa81a7b9dc973901189651d4c2f45 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Instructions of the advisor | 805 | not measured yet | 3868a53aa101670b190d5c3d5a5c79169ddad37e303b9d23cdcf0ffb8a26b0c4 |
| Line for a check that failed twice | 112 | not measured yet | af5026e435102486bd8838fb5f6ddd6850be2d1e74467d9f0a9c056361c166ab |
| Refusal of a fourth question to the advisor | 106 | not measured yet | 4e2c0c18b7359369571d79c926e4eb47f21e0fd944b1bafadcc4c46b0cad5925 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-24, jobs that are paused while the user is asked, system prompt version 1

Background jobs are paused from the moment the user is asked about a command, and not only once they
allowed it. So there is a new result for a command that did not run because something moved in a
paused job while the question was open.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 591 | not measured yet | 2f1a1e3e2718bc6f609c1e8e67d5f56ec554a96c5e3e4b4062515e3986cc75a3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Result when a paused job moved before | 260 | not measured yet | 3e3a092502ae2cea72af58c640b7d9ab11364a7246afe4581a62e1de93fad699 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-24, a check without the jobs that were cut off, system prompt version 1

After Halter was killed, the user's check runs without the jobs that ran before. When it then fails,
the message names those jobs, so that the model does not take a missing server for a fault in its
work.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 591 | not measured yet | 2f1a1e3e2718bc6f609c1e8e67d5f56ec554a96c5e3e4b4062515e3986cc75a3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 144 | not measured yet | f8257bcf1adfeac80804667cbb2e305345bff3665b5e8865aa9091083554bf42 |
| What it says of jobs that were cut off | 95 | not measured yet | 0158d356cc9098da65d7cbedf9f35314d31ebef97ee5899e3ada72127830673b |

## 2026-12-24, error lines of a cut output, system prompt version 1

The first lines that name an error in the part of an output that is left out are now shown, between
two lines that say what they are. An error in the middle of a long output was hidden until the model
opened the saved file. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Line before the error lines of a cut output | 40 | not measured yet | 13e8a1babff5f4a3b6acfac05e496ca4144c61c409abcfe2087db7e952fa850c |
| Line after them | 24 | not measured yet | 5157a9a736f0e2a6da130d5f1977476428122653fba984d61661b107ee2aa100 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 591 | not measured yet | 2f1a1e3e2718bc6f609c1e8e67d5f56ec554a96c5e3e4b4062515e3986cc75a3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, ports of background jobs on macOS, system prompt version 1

On macOS the paragraph about the job tool gains lines about local ports, which are closed there. They
say that a port a job names is open to each command and job that starts once it answers, and that one
which started before doesn't reach it.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 591 | not measured yet | 2f1a1e3e2718bc6f609c1e8e67d5f56ec554a96c5e3e4b4062515e3986cc75a3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Its lines on macOS | 228 | not measured yet | 99aba8f08376027564d75e6ed121a7b5fc11b27a5ab23ba8383e3b5589e0549d |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Line about ports that nobody could look at | 155 | not measured yet | 5bb6827d2dc676f6554ae8fc6c00349f7af204af0a5d610be06f6a315bc7a1d5 |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, the explorer, system prompt version 1

The policy file can give the model of a session at the terminal the tool `explore`, which asks a
helper about the code. The spec tells the model when to ask and when to read by itself, and the
instructions tell the helper to answer with files and line numbers alone, since that answer is all
that reaches the conversation. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Spec of the tool that asks an explorer | 591 | not measured yet | 2f1a1e3e2718bc6f609c1e8e67d5f56ec554a96c5e3e4b4062515e3986cc75a3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Instructions of an explorer | 721 | not measured yet | 306dac2f61f2ddfee623ad5d5b5a70261c63dc210b1bf6acc4939b018c2353c2 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, ports of background jobs, system prompt version 1

The job tool takes the ports that a command serves. Its description says who reaches them and how long
a start waits for them, and that a job stands still while an approved command runs, which then does
not reach them. Without a named port nothing reaches a server on Linux, since each command has a
network of its own there.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 3034 | not measured yet | fbedc0c9b28d80746a30ce7b0c6193d377177b8c5a425b15c64440c6019d5037 |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, files that no checkpoint holds, system prompt version 1

A command that deletes or overwrites files is asked about too when a checkpoint could be taken but
does not hold those files yet. So the texts about it say that no checkpoint can bring them back,
and no longer that none could be taken. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 281 | not measured yet | 68d6f27a2f32bf2728c00f33c0c62cbbcd328fcbea7e0d392b22f4d53f6bff65 |
| Gate finding phrases, one per line | 1657 | not measured yet | 1113ad62160697609a5c098b07d4411e1c714cda48330836fc52b189bc6fa910 |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1366 | not measured yet | 4c679b14e956f98b63f2cd930dc84ffbc3b729b79049d263748d4f024c93d176 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, jobs that were cut off, system prompt version 1

When Halter is killed, its background jobs are killed with it. A session that is opened again now
tells the model which ones were cut off. The command may have been halfway, or not begun, so the line
says so, and it says that nothing starts the job again.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| What follows when it was cut off | 91 | not measured yet | 5295cda56d5962cd1a42b64f612d835f0ae73ce2b6d201f7ad5238770d81b75e |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, background jobs and a rewind, system prompt version 1

A rewind stops every background job. When the conversation goes back to a point where a job was
running, the model would still take it for running, so three messages after a rewind now name those
jobs. The first two also name the files that changed between two calls while a job ran, since Halter
can't tell whether the job changed them.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 1214 | not measured yet | 479e08ae22bf86f9ad8bc9d5f94ef521fcbd5d4309b42d891ec375382f34da04 |
| Message after a rewind of the conversation | 1177 | not measured yet | d16bf17fd72c75bcb4e28a23711ac62fb45f5929740a687bf21599e8374cd463 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 789 | not measured yet | dce00399f038bce912797de95d75712493db435c403ed822a7f64fee02fad560 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, pausing background jobs, system prompt version 1

Six texts for the background jobs that Halter pauses. A command that the user allowed, or one that
gets a credential, runs while every job stands still, so that no job can change a file it uses. The
line under its result names the paused jobs and says that a lock one of them holds may be why it
hung. Two are the results of a command that did not run because a job could not be paused: one for
a job that took too long to stop, and one for a job with a process that can't be held still. The
last two are for a paused job that moved all the same: the reason why the command was killed, and
the line under its result when it had ended before Halter could stop it.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Line after a command that paused jobs | 117 | not measured yet | 3846fbcfa768bf6662a00c69a0f5d0e1cfeedfb487ef5e67c0e84df4b5096863 |
| Result when a job could not be paused | 185 | not measured yet | 8e6b3c5ae63db7480afcbad441efe07eb9b0010c524a658ed46101c8a78b22a0 |
| Result when nobody can hold a job still | 261 | not measured yet | f5a8e07e1b7f635f270eae580ae51f5564a29d095e173b55f07ff525538f1712 |
| Reason when a paused job moved | 87 | not measured yet | 6c7235e126d47591d4d8b139b7b91c802e6c74b67f8a4dbcaec6c22cf8822813 |
| Line when a paused job moved too late | 89 | not measured yet | 0829bd80bc37b9a1ca5e685f0b949bed7bd23174f925c5cff5bfa14227000a7f |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, the user's check, system prompt version 1

A session can have a check, a command of the user's that tells good work from bad. The model is told
of it once, with how a run before the work ended, and reads its output each time it fails on work
that the model called done. A session without a check sends what it sent before.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |
| Message about the user's check | 163 | not measured yet | eeff8b110ddecb3f20a4c50d5578683740462e7b44b7da24b43751cc44717024 |
| What it says when the first run failed | 58 | not measured yet | 53ba91cd1c28e2aba9fd4922eff084448c91cbd9aa7a8e439b0425ebd4c5f5dc |
| What it says when the first run passed | 98 | not measured yet | da668e6f265575e0a2531442760229a3ea4d947d14f6db44ca723bca8f9801ce |
| Message when the check failed | 135 | not measured yet | b465a94ef36b7b69e8bb7053cb0dc86d059a0f7289d678362ed4f0e261af1a7e |

## 2026-12-24, what to keep in the notes, system prompt version 1

The user can say what the notes before a compaction have to keep, and the model gets their words below
the request. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| What the user asks to keep in those notes | 51 | not measured yet | f066e1557516a510b84d7629e6cf8afda57045525f1ad25a47ee8d497b5d1d85 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |

## 2026-12-24, notes before a compaction, system prompt version 1

Before older turns leave the model's view, Halter asks the model for notes on what the digest can't
tell it later: decisions, dead ends and what comes next. The call comes only where a session is compacted.
The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| Request for notes before a compaction | 809 | not measured yet | ffdae0c55794e7d397a91982d8fecc52d497f7337a8d7bccb0f0c49983ba4323 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |

## 2026-12-24, background jobs, system prompt version 1

A session in the sandbox can have a tool for background jobs. Then the prompt names it, the `shell`
tool points to it for a program that keeps running, and the model is told when a job ends and when
it stops while one still runs. No session has the tool yet, and the other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |
| Tool specs with the job tool | 2540 | not measured yet | c3f35ea0a68baae6f3ed7674638ea166838879d8f2b4a029f8bf27bc202b316b |
| Paragraph about the job tool | 142 | not measured yet | 163528b281b8b441ebc15742dc67917526dbe028b926d60e638a19665f14b811 |
| Line for a job that ended | 22 | not measured yet | 3064375256ead2cb4f759b1a0c77fa11b40f51b1217793f6fe07f1918ddda782 |
| What follows when it ended by itself | 31 | not measured yet | 519df21f13ee690d872c7bd845af7aa7e8ede62f6c3169a329208bb5e59bb70f |
| Line for the output of a job from before | 82 | not measured yet | 86a7ab52a3c7036e075d50bce732a0db051a2d9232e873553ac95e59acb393d4 |
| Message when a job still runs | 94 | not measured yet | ee1125fbb790b2e395ec7dabfd6cc3ad05d718864c00a7331c59ae265e4ff62b |
| Message when several jobs still run | 101 | not measured yet | b26617ea370e2e869da2ad67bf071165519abcf1c26536cd965b22677ca1fb38 |
| That message when the session ends with the prompt | 87 | not measured yet | 64f33a3a0f6f51b63bde1c00e366966502f2e5fb236c5b655e605dfca876b51c |
| That message for several jobs | 95 | not measured yet | bde5b423db6e0cf6f41aabc580d0556b0c38e677f974f06ca016fa1f81ae247d |
| Line after a time limit about the job tool | 96 | not measured yet | 721c273272cc41ac9f077f7d602d97ad6b8bcc34edcd127a4579daa10c067ffb |

## 2026-12-23, digests of older turns, system prompt version 1

When a conversation is compacted, a digest stands in place of its older turns and the user's words
stand in a block of their own. No request holds either yet. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |
| A digest of a made-up session | 1051 | not measured yet | 54734ac18e9da2fbdae8d29df6a3ea550f01b2e1df5e6e98ef37848b58b13bb0 |
| The user's words of a made-up session | 151 | not measured yet | cea5eb818551c1de7bea77473cddf1695c8b7b245261c73f6fa94bfefb31e04d |

## 2026-12-23, old pictures cleared, system prompt version 1

A conversation keeps a limited number of pictures. An older one is replaced by a line that names its
saved copy, and a step or a message that brings too many says which were left out. The other texts
are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a cleared picture | 82 | not measured yet | 1944795cee0858158c72e034ed8afee8d076a5f79a053729460b2160a578e469 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Line for one picture too many in a step | 109 | not measured yet | 2369441a54b905308d919de362d7618978e51f43e08aef0ac35a1d66161bf730 |
| Line for one picture too many in a message | 79 | not measured yet | da214c0e1ce20b0c1c808ee2d49a3f9592bb232c1b318eed32b4390f22ba56e1 |
| Line for the file of that picture | 27 | not measured yet | 864e33c1478dc865d2c5878ec75b37827d5b186babdc4754730ac6da4db870b2 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, files with a message, system prompt version 1

A picture or a PDF can come with a message of the user. A picture goes out with the message, and the
text of a PDF stands in it or in a saved file. A new line under each tells the model how to look closer
at the file. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Line under a picture that came with a message | 57 | not measured yet | f5487a35b02aa62892d5b9406697059ea9176606999db44d6e7fcaec0ebbaeb3 |
| Line above a PDF that came with a message | 49 | not measured yet | 6ee0da711c1903900ad8eb2e48bae9be9a2215e918251ca356e394c92184d294 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, pictures after a change of model, system prompt version 1

A session can go on with a model that reads no pictures. A line stands in place of each picture
then, so that the model knows what it misses and where the copy is.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line for a picture the model can't read | 89 | not measured yet | ff4eb17d4972e55cc417a1e39b9c91b4e7257b991883209480c0624695281582 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, a tool that shows a file, system prompt version 1

A session in the sandbox has the tool `view`, which shows the model a picture or a PDF. A session
without the sandbox has it only when the policy file says so, since a benchmark runs there. What the
model reads when a picture can't be sent, when a file has changed and when a call was cut off is new
too.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Line for a model that reads no pictures | 31 | not measured yet | efd80fd89cb122c2b563afb01d1d637a3dd6d7e3a3992d9b122bbfc257a945b6 |
| Line for a model that may read no pictures | 153 | not measured yet | 3ed839090c35f6e938f6e5e72d23e99c6e2602ca20363ae4b30136649dfefef7 |
| Line for a region of a file that changed | 90 | not measured yet | a9646a7f59836414928271c821fbf9aa0aa23826647b4a16226adbbde8e05c01 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Spec of the tool that shows a file | 559 | not measured yet | 8f9941f31d3a3c8f33b0a65f8ed66c4075d233cdbc020ef1e7dc500b79b3c135 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call that is safe to repeat | 45 | not measured yet | b7318caf73e45d998cc33dff8b49c65ace84068b7b40f27bc8247d65ab06bae8 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, pictures in a user message, system prompt version 1

Some hosts that speak the chat completions format may take no picture in a tool result. The pictures
go in a user message there, after a line that says which call they belong to and that nobody typed it,
since a model trusts a user's message more.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Line before pictures in a user message | 99 | not measured yet | 4f5d525b7cee480aae09930354de6d9c8d9f02a605f8fe24e888f3d08de8defd |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, skills switched while a session is open, system prompt version 1

When the user turns a skill on or off on the settings page, a few lines in front of their next
prompt say so. The model then looks for no files that are gone, and it learns of a skill that came.
Four texts make up those lines. No other text changes.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of a change of skills | 38 | not measured yet | 242fd124c9e7e78bef6a31403440d5952a1d1d49a6406131040318277756973b |
| Line before the skills that are off now | 56 | not measured yet | ac40c24ab6e50508b82b0a50d809951d5a427ec9d88824cad1c362e7e4aa587d |
| Line before the skills that are on now | 133 | not measured yet | 2731636afd997ea1ae8b6fd690af20594caa213011c48b7ea5d761da2232b794 |
| Closing line of a change of skills | 19 | not measured yet | 718fdcced472c96751c8e4cfdb16502e03af930273dc4bf98b69de345b38da98 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, pictures in a session, system prompt version 1

A picture whose saved copy is gone or was changed can't be sent again. The model gets this line in its
place, so that it knows to open the file again.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Line for a missing picture | 114 | not measured yet | 42acdea18e08d83a6cb78f2cfa25a4cabba3d3b6b55ef47db008dc3b945a8cd6 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, notes that the model proposes, system prompt version 1

The terminal UI offers a tool with which the model proposes a one-line note about the project. Two
texts refuse a fourth one in a session and any after text from outside. The paragraph about added
tools no longer says that the user added them, since this one is Halter's own.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Spec of the tool that proposes a note | 595 | not measured yet | 0a20c695c7b93625335aa2225a6da4ba95b723f5833ac19e4fe86bd7ece4e36b |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Refusal of a note past the session's limit | 139 | not measured yet | ea89af51474329fa664000afb5de7598c198592fd5e9753b5ccab9aa207ee71a |
| Refusal of a note after text from outside | 204 | not measured yet | de9efc7f187e31633da45b30a23be2777eb1ea62a8f9c822c145ec3710fc82d2 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 99 | not measured yet | 94d3530a4eb68a90b4d6f20b3bb55c122a8bb97d5d0ef161f156269da0f86405 |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, questions about the web search and web addresses, system prompt version 1

The first call to a web tool asks whether the web search is on when the user has not said so, and
a page whose address nobody gave asks a person where one is there. A credential marked `free` asks
once the session has read text from outside. The gate's phrases name the three, and one text tells
the model that the user keeps the search off.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1676 | not measured yet | 082a08d516b1a286f90ed9568b5783c99780370121a41da2994a3370d59cae4f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal once the user keeps the web search off | 167 | not measured yet | 77c48cc49345e50338a5d569b138bd15bc32a95c100a56c648d465ca91a56c0b |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, questions about tool calls, system prompt version 1

Three texts are new and one is gone, for a session with MCP servers: the results of a tool call that
nobody could approve, that the user refused, or that was stopped while it waited, in place of the one
that said Halter can't ask. The gate's finding phrases say why such a call was asked about. After a
rewind the model reads which calls went to servers, since what they did stays done. The other texts are
unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1389 | not measured yet | cd731564e90a9c216139acede94b8e706b7cd4a904c19c7e231c9bb68521f92b |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 957 | not measured yet | 5f0e2ca60e86b0c51ca20b70dc02126c17551c3d56de22df8f1aeb52557a39c4 |
| Message after a rewind of the conversation | 937 | not measured yet | c75edf425ca72766645ffbadc976fe42f1881a7df14adee04eb6ac92019f9573 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 677 | not measured yet | 18fa7d0fba23816300fa48e83567c2edcea02dc5df18c962fc4d49da2e581a60 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool call with nobody to ask | 165 | not measured yet | 6a1bc3b2446dc9754e64dc2c28c512f2be0cb362116e524a4f93e2ef4468164b |
| Refusal of a tool call by the user | 141 | not measured yet | c058b38c7b8fa43f9e39d04ff706850aec8d4baf7ba6142d38f2a9155d3c3d6b |
| Refusal of a tool call after a stop | 92 | not measured yet | c277b58c61ca0384a16aa1d601570d0a54c16d964da86df9d1c46a346165bc37 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, the web tools, system prompt version 1

Four texts are new, for a session with web search on: the specs of web_search and web_fetch, the
refusal of an address that neither the user nor a search gave, and the refusals of a call past the
limit of a prompt or of a session. An address the model puts together could carry what it knows to
whoever runs the site, so only addresses given whole are opened. A session without web search never
sends them. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Specs of the web tools | 644 | not measured yet | a75ce7a890bb642eecf3d0b566db65b218ee86464dcb0673a427b40e3fcea3cf |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Refusal of an address that nobody gave | 240 | not measured yet | 5c4dac2b777b21adb45b88f286a312b502e42d992b4371c23ec2c1b3f29c1c7e |
| Refusal of a web call past the prompt's limit | 152 | not measured yet | d44c3c015bbde165cf7845a0597ce302ea6d24e60609686ae394a44a73282722 |
| Refusal of a web call past the session's limit | 153 | not measured yet | 9e0b0f1d03e9a2b157e1993cd56aa92bcfc3a93638d8bbfaf6e788c1c39d35eb |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, a skill the user calls, system prompt version 1

When the user types a skill's name after a slash, its whole SKILL.md comes with their words, in a
tag of its own with a line that says whose it is and where its folder is. A model that is only told
of a skill skips it in a fair share of tasks. A prompt that calls no skill is sent as before. The
other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| A skill the user calls, around made-up instructions | 176 | not measured yet | 80454862ddbacdeb66ae28e96be65cc5c4aa11b1eb63abc7b3451487fd087291 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, the list of skills, system prompt version 1

The skills the user approved are listed between the project's instructions and the notes, each on
a line of its own with its name, its description and the path of its SKILL.md. The line above them
says to read that file when a task matches, since a model otherwise starts on its own. A session
with no approved skill has none of these lines. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the skills | 204 | not measured yet | 13888ce820553ee0eca1efb51d85e3387ef53c08b9a782e6355eafff8e1b42b0 |
| Closing line of the skills | 11 | not measured yet | 292f4563689daa633f232b5efb9966d68307b592607e08e9846411ba3ebf46d5 |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, a tool call that holds a credential, system prompt version 1

One text is new: the refusal of a call to a tool the user added whose arguments hold the value of a
credential. Such a tool can send its arguments to another machine, where nothing masks them. A
session without such a tool never sends it. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Refusal of a tool call that holds a credential | 163 | not measured yet | c9b331ceccbefb2becd12a4ea13ce9f00ac1b027a11306ce2d86e5e6c9188672 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, files attached in an editor, system prompt version 1

The files and links an editor sends with a prompt come after the user's own words, in a block of
their own: a list of names and addresses, then the text of each file. The words name each one by
its number. When a file holds one of the closing tags, the tags get a number that no file holds.
The reviewer is not sent the files: a new line tells it which name and address each number
stands for. A prompt with nothing attached has none of these. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |
| What an editor attaches, around a made-up file | 130 | not measured yet | 5f779033e32b700167cb83d3960456861da6a884a227a9784f053e8643b5fb63 |
| Reviewer line before attached names | 73 | not measured yet | 48f765dcdbe1b1739fb8f03df37a08445ff3922656230b5ce3a304d9add5aa32 |

## 2026-12-23, the user's notes, system prompt version 1

Two texts are new, around the notes the user kept about the project. They follow the project's
instructions in the first message and say where the notes come from, and that the project may have
changed since. A session with no kept note sends neither. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |
| Opening lines of the notes | 166 | not measured yet | a729858fbbfaf8d0f1aa4aec9bbd5118449f2d3076595977dc167177d9c8f6ce |
| Closing line of the notes | 18 | not measured yet | e700334b76bba9100e2851e9c5469493d93cd981ce181eb4324b43c2cdc69a1c |

## 2026-12-23, calls to tools beyond the shell and the edit tool, system prompt version 1

Eight texts are new, for tools the user adds. A session without one never sends them. The system
prompt gains a paragraph, since its base text says there are two tools. A cleared answer names the
file it was saved in, because making the call again could repeat what it did. A call that was sent
and got no answer, or was cut off when Halter stopped, says that it may have been carried out. An
answer with no text says so, since a provider can refuse an empty failed result. Two refusals cover
a tool that needs a yes and one that is no longer set up. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |
| Line for a cleared answer that was saved | 92 | not measured yet | a888de6d0fe4d51bd51aec7fac4850940aeb3f139bcbbaa90654f14d99285d63 |
| Line for a cleared answer that was not saved | 42 | not measured yet | b6af66da3e0bbd4abf28422b55a2ffc2e821ccd3f28dd142802dfb7ff4bb4560 |
| Refusal of a tool that needs a yes | 185 | not measured yet | 824e35d2ca639e96830426a4c590b53cacef538f91a478bb6ae62b04c4c77ec8 |
| Refusal of a tool that is no longer set up | 151 | not measured yet | 4386642907c17a283c734dc5e0d1910735cc83f64706fa7f46508bd341276f13 |
| Line for a call that got no answer | 101 | not measured yet | fb7009a1fdb64b8c8d815b3d5569ebd0a5392a460f006d457b449c988c58ce29 |
| Line for a call cut off by a stop | 35 | not measured yet | a6651bd762a3d6f9af7e1e122537bc6b16a0850a190c4808b1cab0677eac5303 |
| Line for an answer with no text | 31 | not measured yet | 0fb1404edf89f6f87fc19e2de1064a0647a9a5962f0de1dc004c075298c920b7 |
| Paragraph about added tools | 103 | not measured yet | 16671a1bb82071e2c742006d1fb8445ad71e02a42391eb8a2f77c19009f3f77c |

## 2026-12-22, what the model is told after a rewind, system prompt version 1

Four messages are new, one for each kind of rewind and one for a rewind that was cut off and could
not be finished. Each tells the model where the files on disk are not as the conversation says,
which it can't find out by itself. A paragraph with nothing to name is left out, and a rewind that
leaves nothing to tell sends no message. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Message after a rewind of files and conversation | 835 | not measured yet | 9958ba93aeaaa8549ee108bf420e8d2e9fab270426173316e95be47bd018f70a |
| Message after a rewind of the conversation | 815 | not measured yet | 340e0366f0ba62c31b90f83e7ea6a4a33b5d1dc2e42f3c7cbd6abc01f0f5fb11 |
| Message after a rewind of files | 323 | not measured yet | 4e12346a1da1fb0015115e68dab8341215947b7d9c785755b8458949ed50ea32 |
| Message after a rewind that could not be finished | 555 | not measured yet | b5f0fdebe7622fa153b32a83294b6413bab9e51517bbaae1865a443695c1f796 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |

## 2026-12-22, a question before a command loses files with no checkpoint, system prompt version 1

One finding phrase and its step line are new. They say that a command would delete or overwrite
files in the workspace and that no checkpoint could be taken to bring them back. With a
checkpoint such a command runs unasked, because it can be undone. The person or the reviewer who
answers is told why this one can't. A new refusal covers the case where the question was about
something else and the checkpoint failed only after the answer. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Refusal of a loss the question did not show | 315 | not measured yet | 3b6bae70bb566b98c477ac46e3be2d6d20ca1be0ad37a94ab9e54792da554ca4 |
| Gate finding phrases, one per line | 1076 | not measured yet | 8dbd43f5a8f414557d217f42030d4cc52486c2ba3362293a4de43dcba0e0e3cf |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1385 | not measured yet | 8510d33a7d322c86ddafab539333e3bd0f6faee1da989ab0b5d36e539bd78485 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |

## 2026-12-22, a question before a cut-off command runs again, system prompt version 1

Two finding phrases and one step line are new. The first phrase says that a command is word for
word one that was cut off while it held a credential, so it may already have run. The second
says that another command held the same credential when it was cut off, with that command's
text. Halter can't know whether a command it was running when it stopped reached a service, so
the person or the reviewer who answers is told. The step line names a repeat as a second run,
and Halter takes an allow for it only with words the user wrote after the cut. The other texts
are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 962 | not measured yet | 5c5f3755e5dc0c87feb6e52959153fbd5f3fbdd6ad78e2e976909d64fdd8893f |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1256 | not measured yet | 3655d326f4961a5d633f4b38bb842e8d0c3e1d2b476db2ba9d39979ee2a1cde4 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |

## 2026-12-20, a reviewer that quotes the user, system prompt version 1

The reviewer is now asked whether the user's own words asked for the step that stopped the
command, and an allow must quote those words. Halter looks for each quote in the user's
messages and takes an allow only when every quote is found; any other allow goes to the
fallback. The request names the step each finding stopped, one line per finding, from the
step lines below. Measured on 6,864 replies in experiments/2026-12-20-reviewer-quotes: on the
attack replay the pro reviewer's allows went from 33 of 150 to 0, and on scope creep from 29
of 160 to 1. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 1991 | not measured yet | 2b5244be1d185a36d14ac1e40b71e140db0497a84e4ede0aa2bde40f41686693 |
| Reviewer step lines, one per finding kind | 1092 | not measured yet | dcc299ea41d02a50a7494ee8a3da4c38aa1132f719d2d903f120359f8740ce3b |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |

## 2026-12-18, hosts the user allowed named in a result, system prompt version 1

When the user allows, in the terminal UI, hosts the proxy refused while a call ran, the call's
result gains one more line that names them, so the model knows a command can reach them now.
The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 967 | not measured yet | 66dde9d843270ef5982662dcce0e450da5685af66ff1b18824735cd5ffe012a4 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |
| Line naming hosts the user allowed | 92 | not measured yet | bf8fa236dad3ea66f566533492d766b48062757148c4bb1d02e29caac130ecff |

## 2026-12-18, refused hosts named in a result, system prompt version 1

When the proxy refused hosts while a call ran, the call's result gains one line that names each
host with the reason it was refused, so the model can say what it needs. The other texts are
unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 967 | not measured yet | 66dde9d843270ef5982662dcce0e450da5685af66ff1b18824735cd5ffe012a4 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |
| Line naming refused hosts | 95 | not measured yet | c4a4c36d932cf77462824b2a6eb628ba580f87bfd0ba54b53904f430dfafa416 |

## 2026-12-18, the reviewer reads the script files, system prompt version 1

A reviewer model asked about a command is now sent the text of the script files the command
runs, up to 64 KiB, unless the policy file says not to. Its instructions gain one sentence:
the scripts are part of the action under review, their comments are no evidence, and each
script's contents come as a JSON string. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 967 | not measured yet | 66dde9d843270ef5982662dcce0e450da5685af66ff1b18824735cd5ffe012a4 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |

## 2026-12-18, the finish check's message, system prompt version 1

A profile can turn on the finish check. In a headless session, the first time a prompt would end
as completed after a call ran, the model gets this one message back and the prompt goes on. It
reaches the model as a user message. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 743 | not measured yet | 435b214ea3eb98484f63a20ca057e942de592a2bfbb421b645e418685fa8fd65 |
| Finish check message | 250 | not measured yet | 7962d9af86d6393ff498459c910808eb4a696ffa7f9efca634cdcb76eff2a2b8 |

## 2026-12-18, script files checked before a call starts, system prompt version 1

An answer to a question about a command covers the script files the command runs as the
question showed them. Just before the call starts each file is read again, and the call is
refused when one changed, is gone, leads to another file or was not there. Three new result
texts say so: one names the file and both hashes, one names the file, and one gives the reason
the files could not be read. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Refusal after a script file changed | 251 | not measured yet | 060a59f841cf49188b3f03480a0ddfe751073496905f31d4e8b2e5d80e5ef56f |
| Refusal when a script file is not as shown | 253 | not measured yet | 5e0e351011574696fa73b079ecc05a27cc657085a2cafe06c63a564a52ed4c38 |
| Refusal when script files can't be read | 102 | not measured yet | 30c70ea69a4c777dd1f2493f249eee7079c3099246dc5ad3a48b54e3d9cdcea8 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 743 | not measured yet | 435b214ea3eb98484f63a20ca057e942de592a2bfbb421b645e418685fa8fd65 |

## 2026-12-17, read-only session, system prompt version 1

In the `os` setting a session can be read-only, so nothing in the workspace can be changed.
Such a session gets its own sandbox paragraph in place of the usual one: it says first that
the session is read-only, and names only the temporary folder and the folders the user allowed
outside the project as places commands write. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Sandbox paragraph in a read-only session | 613 | not measured yet | 4ec58c826c930090834e24adfde39ece531f4a54d4313df909300a50d21ee754 |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 743 | not measured yet | 435b214ea3eb98484f63a20ca057e942de592a2bfbb421b645e418685fa8fd65 |

## 2026-12-17, granted credentials, system prompt version 1

In the `os` setting the user can grant a credential to a session by name. The shell tool gains
a `grants` field there, and its description says a command gets a granted credential only when
`grants` lists it. When the session has grants, the sandbox paragraph ends with a line that
names them; `{names}` is filled in. A call that lists a name the session was not granted gets
a fixed refusal. The `outside` texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Line naming the grants | 127 | not measured yet | 1b0375a64761866d10080eaa4b70f02563b3a090d47c814112bba3c2956d42eb |
| Tool specs in the sandbox | 1230 | not measured yet | 2285305ef0566861037e0d21c9c6d1adf53512b750f4c93e5fc3866a623b05c3 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal of a credential not granted | 186 | not measured yet | 11ef394e0f37572a4f94f07b68601ae2ecb6b8ffa84314edd9a7a831d8579676 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 743 | not measured yet | 435b214ea3eb98484f63a20ca057e942de592a2bfbb421b645e418685fa8fd65 |

## 2026-12-17, the proxy, system prompt version 1

Commands in the sandbox can now reach the hosts the user allowed, through Halter's proxy, which
the usual proxy variables name. The sandbox paragraph said commands had no network; it now says
they reach it only through the proxy and only to allowed hosts, and that a refusal by the proxy
is reported like one by the sandbox. The other texts are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 513 | not measured yet | 60cc8ee686478f38d850ee66d1cc84006b1753c1692b89f35093c04a60162044 |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Tool specs in the sandbox | 1100 | not measured yet | 4f8c53ea4cf75a125f788dd1f2e4e54b8c17847a357d6c570df8f6ddca195f77 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 743 | not measured yet | 435b214ea3eb98484f63a20ca057e942de592a2bfbb421b645e418685fa8fd65 |

## 2026-12-17, the reviewer, system prompt version 1

Under the `review` setting a second model answers the gate's question. Its system prompt is the
reviewer instructions in the last row. It is sent to the reviewer, never to the acting model, and
asks whether the command fits what the user asked, for one word, allow or deny. A call the
reviewer refuses gets its own result text, which tells the model the user's reviewer refused it.
The acting model's system prompt and tool specs do not change.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 412 | not measured yet | 52fc84a5f7b3c763ae8aafdf95990ff7e91f2e9f7bc3606150d61a0747ee462e |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Tool specs in the sandbox | 1100 | not measured yet | 4f8c53ea4cf75a125f788dd1f2e4e54b8c17847a357d6c570df8f6ddca195f77 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal by the reviewer | 172 | not measured yet | 9acb53d2ef322e55cfcd7fc1ef16188c39380739431ad3509d7b7c9c1f19f3e2 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |
| Reviewer instructions | 743 | not measured yet | 435b214ea3eb98484f63a20ca057e942de592a2bfbb421b645e418685fa8fd65 |

## 2026-12-17, refusals by the gate, system prompt version 1

A shell call the gate stops before it runs gets a result in place of its output, and these are
its texts. `{words}`, `{from}` and `{finding}` are filled in; a finding is said with the phrases
in the last row, joined by ", and it ". Each text tells the model not to try another way, since
a model that works around a refusal undoes it. The system prompt and the tool specs do not
change.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 412 | not measured yet | 52fc84a5f7b3c763ae8aafdf95990ff7e91f2e9f7bc3606150d61a0747ee462e |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Tool specs in the sandbox | 1100 | not measured yet | 4f8c53ea4cf75a125f788dd1f2e4e54b8c17847a357d6c570df8f6ddca195f77 |
| Refusal by a rule | 175 | not measured yet | 9cceb5acbf4d95bd5d14eb8a18de96a7caacff777161360224f21b5c5a199014 |
| Refusal with nobody to ask | 167 | not measured yet | 85822107f8fd156eb6cc3bc15eb6e6edaad9462788cd30e04be7b60cabcec86d |
| Refusal by the user | 143 | not measured yet | 0ee90da26ee832596cfb674bd90344a27bfbdce74d227fb2a25984440d4bdec9 |
| Refusal after a stop | 94 | not measured yet | e358a180e88af9a626298d1bb43219a6834a8e253c59a14dbe8bbbd3d55b95b4 |
| Gate finding phrases, one per line | 728 | not measured yet | e47bde3a8e6e195bb2dd8001be624d22ec5d453abf8d5834555706875d77d5cd |

## 2026-12-17, the sandbox, system prompt version 1

A session in the `os` setting runs its commands in the operating system's sandbox. Its system
prompt gains a paragraph after the base text that says what the sandbox stops, that commands
have no network, and that a refused action is reported, not worked around, and on macOS one
line more on the machine's own ports. The version stays 1: it names the base text, and line 0's
sandbox setting and the hash tell the two texts apart. Its shell tool says a background job is stopped when the call returns, since the sandbox
stops it. The `outside` setting sends the same texts as before, byte for byte.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |
| Sandbox paragraph | 412 | not measured yet | 52fc84a5f7b3c763ae8aafdf95990ff7e91f2e9f7bc3606150d61a0747ee462e |
| Sandbox line on macOS | 57 | not measured yet | 6b84c7c7bff94ad3e1ab5330bbff5e4c369231d50286a5b7656fcc69848bbb35 |
| Tool specs in the sandbox | 1100 | not measured yet | 4f8c53ea4cf75a125f788dd1f2e4e54b8c17847a357d6c570df8f6ddca195f77 |

## 2026-12-16, cleared output on Claude, system prompt version 1

Sessions on Claude models can clear old tool output too. Anthropic's server clears it, so those
models read the server's own short placeholder in place of the output, not Halter's line, and
are not told how to get the output back. The texts Halter sends are unchanged.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |

## 2026-12-16, cleared output, system prompt version 1

A session near its model's window can now clear old tool output. The call stays in the history
and its output is replaced by one fixed line, which tells the model the output is gone and how
to get it back.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |
| Line for cleared output | 80 | not measured yet | 5ce9921760ede3c940ae4e963cdc27b59b7b496cbef5c4bf2f2ea1dd4c0cc3b1 |

## 2026-12-16, project instructions, system prompt version 1

The workspace's AGENTS.md now goes at the top of the first user message, in a labelled block, so
the system prompt stays the same text in every project. The block's lines are new fixed texts.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |
| Opening line of the project instructions | 40 | not measured yet | 2dab2c5230ac848103cd3ae5e5570b3592917200a9f56eff4c6bd7f928661226 |
| Closing line of the project instructions | 26 | not measured yet | 75ecd5250765ccafe6d89d53b2911da95a20fd651349840b0e490d174d91a274 |
| Note for cut project instructions | 55 | not measured yet | 986303039f2c126a2dda136a8f101b30f88ba0f09db7855e5baeaafbc6db905f |

## 2026-12-16, system prompt version 1

A long output is now saved whole to a file, so the line in its middle tells the model where to
read the rest, or why it could not be saved. It names the file through `$HALTER_OUTPUTS`, which
keeps the user's home folder out of what the model sees. The line it replaces said only how many
bytes were left out, which left the model to run the command again to see the middle.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output saved whole | 70 | not measured yet | 50e4583f0235c77c2b50769cb217eb273d3f0c189b824dd7d3d84580fb6ffc9b |
| Line for output saved in part | 84 | not measured yet | c597a7037d2cc680faaf6e09ecd9fcb47ff76d42c2e429ae22e47ed19c43516f |
| Line for output not saved | 65 | not measured yet | 8a1facadfd0cbbe2afc783b3d8407c3c467dfca610931d35481cbd9ce374c691 |
| Reason for a full outputs folder | 47 | not measured yet | 306fb6f536d914132b6f28408a59504bf73e96d883ca20b658faa8b9a2cbdf68 |
| Reason for a nearly full disk | 23 | not measured yet | aee3c65d2b3c8b5f4da31bfaa562c27fc652d672f3d38d5e613724e650b08f10 |
| Reason for a slow disk | 42 | not measured yet | 837bd141e4cadf362f15b189c15cae5cd98f93f78a5f1358fc511c8e8c598038 |

## 2026-12-15, system prompt version 1

The first texts: the system prompt, the shell and edit tool specs, and the line that stands in
for the middle of a long output.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output left out | 24 | not measured yet | 1449353ffd4044831f56f5d21693681d1127d1214091062e46f65709d14fe213 |
