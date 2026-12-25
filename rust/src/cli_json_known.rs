//! Known historical SHA-256 fingerprints copied from `octavo/helpers.py::KNOWN` and
//! `octavo/rules_known.py::KNOWN`, plus embedded fallbacks for the bundled templates used by
//! `octavo migrate --json`.

use crate::build::templates;

/// Bundled helper template bytes by relative template path (`octavo/helpers.py::HELPERS`).
#[allow(dead_code)]
pub fn bundled_helper_bytes(rel: &str) -> Option<&'static [u8]> {
    templates::embedded_template(rel)
}

/// Bundled `claude/en/<section>.md` template text (`octavo/scaffold.py::rules_update`).
#[allow(dead_code)]
pub fn bundled_claude_section(name: &str) -> Option<&'static str> {
    let rel = format!("claude/en/{name}.md");
    templates::embedded_template(&rel).and_then(|b| std::str::from_utf8(b).ok())
}

/// Port of `octavo/helpers.py::KNOWN`.
pub fn is_known_helper(name: &str, sha256: &str) -> bool {
    let list: &[&str] = match name {
        "octavo.R" => &[
            "1fc41a6eb0352a9317a6c440e427d984e35d4ddf8de331f048bc8c779ca59634",
            "25658298bf8045b4a845d375b8f9cc931756b8c43ca50244b7100db82b98d8dc",
            "55ad1f03979dd3f56fcbda75ec34eb6baa691481a352ae4d53e726848e58d57c",
            "7386c693693b9a607ecbb24e36070bee0e09db171b5e420a4fd6ebfdf7202e1a",
            "a43ec85b2f7059babd74fc934436f6ca538a19fc0eebc10f4432ba7230d1875b",
            "054d36c35adf4ec290e633dd5a7e7171f94de7477331e960e549031e60439356",
            "ce4a3ba3b0b0a80f3b5561c7db70828a95e4bf71adc8ef84994833ef7da5244b",
            "e14521c2e01ac1cd59c817040fb9744022874ae25ba8766a00115184983dad84",
            "62a1b664481b5f692b736557ce25db5d57d63a6de61d510b9b5489c32c0a41ca",
            "5675c81d4744a2466344bf7c683af120a1cc440b5463770290142d2737e01d81",
            "b3c5d4998bcae8227b267b79384089b342c813bbd4336bb37130b8ececa93f0d",
            "898e8a110bf74ef8cc784eb085fe14a82b583c43d0f14f04093f445795527568",
            "59ef645e12b8c04913409430d05e57d04dffae7929faf4bf51654bca3055185b",
        ],
        "octavo_helper.py" => &[
            "0a5639f2bf81edbd21e8eefe3fa054bd6a18c273f130643936de8639ca113626",
            "6fdf80c0775595a04c3729eb99145984705fa71999f1503abd260fd6f97ecebd",
            "ac27982a31114912d7e2c09074ed5240a8d8ad5ed15aac21986860cc69837ae9",
            "95f56c74ea49aecccdace560bddd7f89e2ac02e260f246faf9112b237c4f0182",
            "76da57c5a97e34d98b2c7f37f4fe8d3ed17f5695d8b144eee677c3b24dc14b67",
            "a621626a860c66354ccadc203ea12a88edc811d44ff03ac5efaba84fbf97f623",
            "bdc64aef8c2c55b52184de34a51859e89faa0340cb5f8433e69ce0bb8d2c4660",
        ],
        _ => return false,
    };
    list.contains(&sha256)
}

/// Port of `octavo/rules_known.py::KNOWN` (checks both `en/<name>` and `ja/<name>`).
pub fn is_known_rule_section(name: &str, sha256: &str) -> bool {
    let en: &[&str] = match name {
        "analysis" => &[
            "7f4579e52df3abce05f06fc83a6975c5b40c34a564149195cbb1a42caa1a6a69",
            "f2131d56516e4aedb3d1f324a7367b834c6ad4ceb7491c9af619825f5fda5454",
            "f9de4ec0248340f6079ba11570ce22a8af2137353c7c866e5db1bb3c62e6594a",
            "0d69ddce924280fde4c4c369217a5d155b3cd4b4be0c2e50ab0c5bcb5cb7f1fe",
            "202de6222bdcd4dd33069ab14086db796ac6f784221055efef1699bc99d6192f",
            "38cf6e72e9f1e79acceea937d4b22a311cede36d0adf8ac7395f886c911e28d1",
            "99cee70d644a9975c7ff7855409d97a2eaf042a5a638d4399bf1dabe7b656a43",
            "c54142fc109cb3d30c63f268b462b0a0a19a716766914f01476df69a37b40950",
            "c740e8a0a045799585f5a4d3878b85b633477d7b13f975a60e5707d5a31076a2",
            "d54d4379cc4bedb65d0e2adc51ef73d8d34a2a2540b0116cb1986d63e6ccf556",
            "dac3335027de9cf5c31ce619425bdf906a2ea9e4102d4a01e16cb45b76effd21",
        ],
        "analysis-python" => &[
            "7f11cd499773e5c479af3e8e21cf6791dbad8c9534f8a6d558b4f528f9c70fbb",
        ],
        "common" => &[
            "d6abe70d4e453ffae9f4109054d0c5376986ccaa1772de3fee7ea54e1e32a04f",
            "6875d2ac0cb1ecf41d96efd71da52728dc76cfd42b630e4d604a75ca0277811d",
            "0bca6fb22a399a7ad2060e5a131e8ef9239851efb51d778d3609bf01a67c4761",
            "2e9eca27e68aa9b8790a798770529ba47cae7012a80a722efe5ed4825c47c774",
            "b79e633c817ab42bad2fce2e6dd485fe841d36c68ac91dbcb564ce157393ff8a",
            "cb619023d541e7f6c0d9be7ad3ecff6db0c47744ef809a6fed017a49ee801091",
            "0537ec39223d839a5c89306465e2bbf6a787f519b8e0fae1fbdecb4bb103a8c5",
            "09e33d18d8bacf2b1958413da20a9974dacd1d318a157c2ef47674311cd90d74",
            "1c3c174f392cd86c758b0cd0f2cabf37ca8c39263e1df7be200b1605e55a5123",
            "28d43991f14ae9ee86a7b6d57c4a7b47e24d63c78ffd25ef3d3d488fd3e43746",
            "2981cc67586e686c1e84585a8bdebf3e0596dcc696ada0e9c51d478bdc032209",
            "2e42cf4bdf8182f50753287c71609cc67453aa35382666dca4e7dd480d6ad418",
            "365a806a2e28b94621900ab7e601195dc8e142122f87f830152f7fb266c65b61",
            "397245ae2688415de2b9a2782974aabc7682d4c93b68f1e682ef1b75584032eb",
            "40621c52e4af91bdfa991fa4b97838aa7bb1bcfbeb1c315617456d53d2ebb1ee",
            "539209480d4f4c38098ae3d069bc2e1457ec0057d0480dbff8f9ad58572d59c3",
            "63f93e6e99caf8d677514fc25dea270b611dcd512220f2545c6ebea4e1e1e276",
            "6af61b558886f5abb44cd2eb5c90dd2d64c316641a5410957b8b20126ef3e5ff",
            "7c86f682ea3b95614f22009dc995dbc4721b4588031583cd5b608fda2a0e12ee",
            "8ab6f8836609166f4ce7199eda6ec57c47207b7571feeadcd6fb1419d97a505c",
            "93178e777003b28b232155dd3d99978ffcd26b09563c2c1ebda3979ca9c2f9b4",
            "98d0cb46669d9e0b630fea1a75be0d1e974969e8a964e9006e3eb7fe0d4d470b",
            "a22a4d07fe6bcec9053e94e07ec32530d3d47f6a635b73f0d22b4c113bf81c18",
            "a709a9afc8ac9db43d9589d7291e41bca4f8e4f111ec05404030e5ab3f5b2e13",
            "b751a901c2b482e16f2a806579bda2103643b1c56b6de65724b6b16139d5a55f",
            "bd274706a46e35ce2acf0632f3f3658816f1786293817c3d946d1f6162f35692",
            "c3f51ea09e55b15e7432752e2535459e5412be894d4ffa605f0d8cf3ddf8e7a4",
            "c7c867d270a54b0c78808f8186eac9927377b602b864b19739a5fc4f746dfce1",
            "ee0c28c545dd8eb7e51ce3a27e98d27889e8dfcca815e463aee58a17cf63a09a",
            "ee895c97f0702edbd1b8cb729db2609645e323fb186515cf11d7d2c385a51253",
            "f98e0f7971f6461370c2b3adab467352776ea03e8c2be4e8f7bbcd4df6b7ffea",
            "fbc2b0d835f7bcf34767b5c9a6651c9ee8c6a54a0e104a93f9d7b123ec9929b3",
        ],
        "paper" => &[
            "33fe5bba50d27641549920d2ab6b4066ebf5859e6e239e0846ea222351b81cb2",
            "3639105651758fb71f0604b2abbb439b4c9c30f471c35a54d3a0573d488eed7e",
            "473c2c94a48c09afac36f38a1fe061a476422746ddf40166b00fbe67ec022df6",
            "6d2e4e3f83c1789cd2369d0a8228bb987f2018dcaca5b3af6a64b1271457ee3b",
            "a6723327647030a3220c83fc1ac50afd61d0c619ed90820f6ae15e7e86f2d86e",
            "b11d333f58e9d2d74928853ac50e824a2edd6458c1bfce698280a31c6924600d",
            "b7fcd4d908fc80b8857aba7e499b52d06278b3157d77a1c23b34c8c404d94e5b",
            "d71e74df9dc37f19468c4f9bece7579276411a972d3ddadd973eefe684ef0e5a",
        ],
        "poster" => &[
            "4dbb599135a72c9e67162de951ef8a302f27a658dde038cbd9cb3939306709da",
            "65a907f204ac293953b8e644cb5a4833b362c7df2fbf26685aa9d04ddbb0820b",
        ],
        "slides" => &[
            "0067aa2aa3a7e407809d76d7bec0fd33e4605be0eb74b448903af399fd94b989",
            "02f42ccb129a24cef66b8a8883f4449c412a48296e33791ccb5822d4bdb43a1e",
            "041a528fc292507be45393a3789e140a80554b620c41e49b7c8313f038a493d7",
            "06f282c26cd5702b129cdc8592873f9449877001d305287862243098626201e7",
            "3026cd40f4de5c3e4bf8ca43dd9a76b83ea39f83f6611f01681315f140f1284f",
            "42ce46fddbc593ed92adf8ac3c6ff973de9d6a76264c2703a9a5ef84db02f8d8",
            "764286c0a8f4be16caef23de42853d8bd61dfd0557292aaf96b492f36a545964",
            "b5f64a2581dd7029e5602e1354ef558915514898bb7b7f53232a932bd5598426",
            "bf9c768d697fab5a7bb5cf7714266eca5449294eb0d9a562d69394c694dd4b84",
            "c416a116eb3c84ab09a08ac9b5642a6fe8d01506bc8b9bc827006a8f965ce970",
            "db81ac306b9373440c30f2e7098327591165c1573338b42dac2972502a497364",
            "df1523a099dcc79acbf4541b66ed0c2eea6504a120a5352e871fdc5f5aced0cb",
        ],
        "stub" => &[
            "87341657b986778f7931efdc08fc30f86c6a108dc87aa34aaffcfd4f654f51ad",
        ],
        _ => &[],
    };
    if en.contains(&sha256) {
        return true;
    }
    let ja: &[&str] = match name {
        "analysis" => &[
            "65ed9c446909e7357d7493ed546c0325ef22a00e3e5a1218578225863fe91b23",
            "44bfbfa286ba71e8abc746b98c2b3cea7ae2e9982d5cbf4f5f345c81901562da",
            "31b28cf2224534ba1a2e5f53875e881153fbd12280b653582f373cd10cb84c4b",
            "62beaf837cc563007c64b7174cdb82283ded14e115aaa797f449948d5235c6db",
            "9ab9a00b1c0760be178dee7eba4cfe1fcbd506bd04ab18d735ef48873e79b415",
            "ab59a19cc8748a7f54fb5e24b079baacadcdea829630a7333a058465fdce3925",
            "ce4c62e2de7703e269f87f5afd0e3df6fb4347da6993fe2976017c74e99b54b6",
            "d22d0466225bd3e17477ca56bda3a4dfd801e87600c0f957475417ffbc4eae75",
            "d58aec5c0a575ae5b8223acadcc0bb44144d4756696e4c917ef456b4f515e334",
            "d7172539fcd8817f23a2e97ef07e22bb05ccf6bee30ac83ac4035f303bb81296",
            "f7c7165b57675276166f37cf04f66d764337d1ac6837baeac03e2aa59b1176e6",
        ],
        "analysis-python" => &[
            "b329c9d5d482ae8ad96732bd59d366643e6ca0120112c2845498efb0e789bc30",
        ],
        "common" => &[
            "0581adb6cbd34abf9188defead33bf87298695d93c035f852cd534b11cf27602",
            "27f22f40a22bc7ae5b6255e0b85bfb8c8d1087c098545b72d26d51e94bcf011b",
            "28ebaab04cab520e95e54467f99ca8ac328a246897465197ba7a7a63c91badcc",
            "2b5963dde0b5147c6f0e322380f28957abfe38511ab07c55ee0cdb91e6ba4420",
            "2f387f872d8a4330dbb33298eab38c6fcc83fb3de202b093bd2429792115c63f",
            "394ed81f5cfb5c6afa38eef4c6016ed77971bf0bb917fbefd84fdf527aff7fb2",
            "4ec59b8253f6f01cbf1747bf5e41efc866b3873c19f4816fdcf4a962b764be35",
            "506deaf0db97ddabec639e2a8a0f725b55f5bb19755ab3f12b0554fd3195969d",
            "52c8a9e6a8c1670a37697ac97bd0de178fd4556e0d6a1ada03fc742262b5c5cb",
            "617776ac7bbd0a21994dcce543b0e63702adee6e16b65ce94c89d1f6054e973b",
            "690e5f14b52b72cda8da0ab65a8b2dbc6a2af5d84e42bfec1b07b5627b2323d7",
            "6b8c852fa274ef6d50378ea2c5c43f8a0bfaaf992050e0cb0e4d7732264cd626",
            "80ddba44b10173d3f8eaf45bb5db8051efbc1e7f1fd0de84f976716955538d3c",
            "85ab13fbf250bc347529ce6a26b1cea6b90f8ee2798eb2b9629c5ddabdade580",
            "865e6e0e1ea9ff89a74b1b7e0756209e1633e3d6bd211b26f837ce15bf22899a",
            "88e8313ff947be48854953bd25967c0622480531c50e8b264ff69860c68865f8",
            "91ac0b977d3872db06f6ff395631ab3007b3cee5a9a9b4889ad03f95d4b8b992",
            "9d85e1f071cf9ed0f1f90d526b3b1c448985143624792cf3c57691f5cff7d94e",
            "be8e47e98c0d25243f389ab777e5e6c6a06527e48b8ba12e61331c9da2c199cc",
            "c237e41c5c6c416ed700725961f5f6fcaeda372fcd0da99baecb2833a5c2deb6",
            "c7f700dd1e11c1cfe860fb3efb74d534419f38bd0c26400fd3a78cc97175c420",
            "d9383026583ede06202568c81cb33f4b3ee5c352b57302a2c526ac90d3c2296c",
            "dadecc16aa732f9ec7e969d37588dda794e423a3f19afc215c0aab2938fa35ef",
            "db94da64fe744c9e728051d400cc571883012c663902d1af0d71fab51c9a0700",
            "f14e23bced32bf08205b0ead9eddbc306214d9916b031d04f18c71986cc97691",
            "ff8e11730a139a53c876f7cd1165fc967bb587a9b34ef39b90961255034f135b",
        ],
        "paper" => &[
            "14204cf9a96f977e3252c7ac1efbdb149ac08c2d8f3677228a59147dc11ad0e0",
            "34615bfc6800baa1545d241d2d20ad2db37c00169530f7fa795ac2f8eabb2035",
            "4397b45b45a0f800b5baab1a1a879809b10b4eb7e98b3d27aed0b346af7f32bb",
            "6a96d21f113de0aa094d6efc99961df834af8c4aa66499502088ada438631d53",
            "caefc5e43a295a0300c911e0f3b7f05e2c07d62073d2c96e53b6588342cfd35a",
            "e225b8b6d39b2f66d61350f19c424161c3b99eddd0d8c14bbe835fbef4bf28a6",
            "f81650d77b4c79e43b54c5b35be38bc39cba0e01355b91b4796eddaae30c8f22",
            "fe0704073ac6bff0843847ff67d56091a18f9555c75c4b752d1a2bcc4400ca19",
        ],
        "poster" => &[
            "81ad412aa4d3881967cf83cc7755eab75aa87511eacde8aa0edddcc536834072",
            "cd40c5a34f932afa7a07de85b1e7360dc42c13efb8b529072ddac20f9154cc62",
        ],
        "slides" => &[
            "1e9a75ced1ad15433283b93f332520499c4fe0543d0d0725bc35d365089da4ef",
            "2d20ad12117b80234d178c11f53938bbe905d6ebc877aaa599cd72133e4afdcf",
            "36c6cd31282110eb4f96520b1b2c9eecc4d290327ba3b2226356ae5e375ba14a",
            "4239ffd61656f86723450b59b2aa6bd0e753fc20531bd50c4b366d6835822148",
            "8502ad90bdf4fe2d44c29440c123d36cce7bc4ad845213d749174cfe8a3bf452",
            "89a8f9733d2ab2fa0054f6468b311aacd4fec5e3460de509be5c3ff283dbb0a5",
            "9c7800da9916cfc0f41761fdd4db64864f8986865f9ee7b2919c67e874844019",
            "a89de4f3f71c62954e2eb12bf65b144d2d61e847d81eae8f26d7382bb7ccd0cb",
            "b33c671c43f5974bc25e310f1722b916aa7f0670c206e4ed6895b069cc8429b4",
            "bb419da6db7dc7cceeb065613f94b2bd8a0228016172da9544e89eb6e4d2e37a",
            "bcb672e9de9a38f6bbf229b10d8fecac6c135cc8dc82258ccb433b4e61cf74e2",
            "c11ac9a32ee986214eccf6c1c8e51a780e82066abe60e72e19a01e798edb122b",
            "fb7d4810afb645fd2fc805ba24083397b29e0c71dea1974319731fed1e7b0857",
        ],
        "stub" => &[
            "10efc4e27c66cbae81a905c0f51d95120d36755f58d5e343b2cd029e39f23dc0",
        ],
        _ => &[],
    };
    ja.contains(&sha256)
}
