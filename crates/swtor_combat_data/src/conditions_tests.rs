use super::*;

fn field(id: u64, value: Value) -> Field {
    Field { id, kind: 0, value }
}

fn fields_from(items: Vec<(u64, Value)>) -> Fields {
    Fields {
        class: 0,
        header_ids: Vec::new(),
        fields: items.into_iter().map(|(id, v)| field(id, v)).collect(),
    }
}

/// One test of a record: its kind and its other fields.
fn test(kind: i64, items: Vec<(u64, Value)>) -> Value {
    let mut fields = vec![field(known::CND_CONDITION_TYPE, Value::Enum(kind))];
    fields.extend(items.into_iter().map(|(id, v)| field(id, v)));
    Value::Object(fields)
}

fn not(test: Value) -> Value {
    let Value::Object(mut fields) = test else {
        panic!("a test is an object");
    };
    fields.push(field(known::CND_NEGATE, Value::Bool(true)));
    Value::Object(fields)
}

/// A whole record. `logic` 1 is "all of them", 2 "any" and 3 "exactly one".
fn joined(logic: i64, tests: Vec<Value>) -> Fields {
    fields_from(vec![
        (known::CND_LOGIC, Value::Enum(logic)),
        (known::CND_CONDITIONS, Value::List(tests)),
    ])
}

fn map(ids: &[u64]) -> Value {
    Value::Map(
        ids.iter()
            .map(|id| (Value::Ref(*id), Value::Bool(true)))
            .collect(),
    )
}

/// The records a test reads.
#[derive(Default)]
struct Made {
    records: HashMap<u64, (String, Fields)>,
    quests: HashMap<u64, u64>,
}

impl Made {
    fn with(mut self, id: u64, name: &str, fields: Fields) -> Self {
        self.records.insert(id, (name.to_string(), fields));
        self
    }
}

impl Records for Made {
    fn record(&self, id: u64) -> Option<(String, Fields)> {
        self.records.get(&id).cloned()
    }

    fn name(&self, id: u64) -> Option<String> {
        self.record(id).map(|(name, _)| name)
    }

    fn quest_of_text(&self, text: u64) -> Option<u64> {
        self.quests.get(&text).copied()
    }
}

const ALL_FACTS: [Fact; 6] = [
    Fact::Missions,
    Fact::Companions,
    Fact::Items,
    Fact::Abilities,
    Fact::Effects,
    Fact::Events,
];

/// A player about whom every group is filled in, and empty.
fn player() -> PlayerContext {
    PlayerContext {
        filled: ALL_FACTS.to_vec(),
        level: 50,
        ..Default::default()
    }
}

fn answer_in(records: &Made, fields: &Fields, ctx: &PlayerContext) -> Answer {
    evaluate("cnd.test", fields, ctx, records, 0)
}

/// The answer when it is known.
fn known_in(records: &Made, fields: &Fields, ctx: &PlayerContext) -> Option<bool> {
    let answer = answer_in(records, fields, ctx);
    answer.unknown.is_none().then_some(answer.holds)
}

/// The known answer of one test, checked together with its negation.
fn one(kind: i64, items: Vec<(u64, Value)>, ctx: &PlayerContext) -> Option<bool> {
    one_in(&Made::default(), kind, items, ctx)
}

fn one_in(
    records: &Made,
    kind: i64,
    items: Vec<(u64, Value)>,
    ctx: &PlayerContext,
) -> Option<bool> {
    let plain = test(kind, items);
    let holds = known_in(records, &joined(1, vec![plain.clone()]), ctx);
    let negated = known_in(records, &joined(1, vec![not(plain)]), ctx);
    assert_eq!(negated, holds.map(|h| !h), "a negated test is the opposite");
    holds
}

const YES: Option<bool> = Some(true);
const NO: Option<bool> = Some(false);

#[test]
fn joins_its_tests_and_lets_a_known_one_settle_it() {
    let ctx = player();
    let yes = || test(KIND_IS_PLAYER, vec![]);
    let no = || test(KIND_TEST_SERVER, vec![]);
    let unknown = || test(KIND_ACHIEVEMENT, vec![]);
    let of = |logic, tests| known_in(&Made::default(), &joined(logic, tests), &ctx);
    assert_eq!(of(1, vec![yes(), yes()]), YES);
    assert_eq!(of(1, vec![yes(), no()]), NO);
    assert_eq!(of(1, vec![unknown(), no()]), NO);
    assert_eq!(of(1, vec![unknown(), yes()]), None);
    assert_eq!(of(2, vec![no(), yes()]), YES);
    assert_eq!(of(2, vec![unknown(), yes()]), YES);
    assert_eq!(of(2, vec![unknown(), no()]), None);
    assert_eq!(of(3, vec![yes(), no()]), YES);
    assert_eq!(of(3, vec![yes(), yes()]), NO);
    assert_eq!(of(3, vec![yes(), unknown()]), None);
    assert_eq!(of(4, vec![yes()]), None);
    // A record that does not say how its tests join wants all of them.
    let unsaid = fields_from(vec![(
        known::CND_CONDITIONS,
        Value::List(vec![yes(), no()]),
    )]);
    assert_eq!(known_in(&Made::default(), &unsaid, &ctx), NO);
}

#[test]
fn an_unknown_test_names_the_record_that_holds_it() {
    let nested = |id| {
        test(
            KIND_NESTED,
            vec![(known::CND_NESTED_CONDITIONAL_ID, Value::Ref(id))],
        )
    };
    let records = Made::default()
        .with(
            1,
            "cnd.inner",
            joined(1, vec![test(KIND_ACHIEVEMENT, vec![])]),
        )
        .with(2, "cnd.loop", joined(1, vec![nested(2)]));
    let ctx = player();
    let unknown = |id| {
        answer_in(&records, &joined(1, vec![nested(id)]), &ctx)
            .unknown
            .expect("it is unknown")
    };
    assert_eq!(unknown(1).record, "cnd.inner");
    assert_eq!(unknown(2).record, "cnd.loop");
    assert_eq!(unknown(9).record, "cnd.test");
    // A record without tests says nothing.
    assert_eq!(known_in(&records, &fields_from(vec![]), &ctx), None);
    // A kind nobody works out is refused, and guessed to be met.
    for kind in [29, 37, 47, 84, 100, 129, 130, 143, 999] {
        let answer = answer_in(&records, &joined(1, vec![test(kind, vec![])]), &ctx);
        assert!(answer.holds && answer.unknown.is_some(), "kind {kind}");
    }
}

#[test]
fn a_test_for_credits_counts_them() {
    let test = |ctx: &PlayerContext| {
        one(
            KIND_CURRENCY,
            vec![
                (CND_CURRENCY_AMOUNT, Value::Int(1600)),
                (CND_CURRENCY_TYPE, Value::Int(1)),
                (CND_CURRENCY_OP, Value::Enum(5)),
            ],
            ctx,
        )
    };
    let with = |held: &[(i64, i64)]| PlayerContext {
        currencies: Some(held.iter().copied().collect()),
        ..Default::default()
    };
    assert_eq!(test(&with(&[(1, 1600)])), YES);
    assert_eq!(test(&with(&[(1, 1599), (56, 9000)])), NO);
    assert_eq!(test(&with(&[])), NO);
    assert_eq!(test(&PlayerContext::default()), None);
}

#[test]
fn a_world_event_started_by_its_signed_number_is_active() {
    let id: u64 = 0xd768_59f9_2172_7831;
    let ctx = PlayerContext {
        active_world_events: vec![(id as i64).to_string()],
        ..Default::default()
    };
    assert!(ctx.has_world_event(Some(id), None));
    assert!(!ctx.has_world_event(Some(id + 1), None));
}

#[test]
fn the_strict_reader_gives_an_error_with_the_name() {
    struct Source;
    impl PrototypeSource for Source {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            Err(name.to_string())
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            match id {
                1 => Ok((
                    "cnd.known".into(),
                    joined(1, vec![test(KIND_IS_PLAYER, vec![])]),
                )),
                2 => Ok((
                    "cnd.unknown".into(),
                    joined(1, vec![test(KIND_ACHIEVEMENT, vec![])]),
                )),
                _ => Err("missing".into()),
            }
        }
    }
    let ctx = player();
    assert_eq!(evaluate_known_in(&Source, 1, &ctx), Ok(true));
    let error = evaluate_known_in(&Source, 2, &ctx).unwrap_err();
    assert!(error.starts_with("cnd.unknown: "), "{error}");
    assert!(evaluate_known_in(&Source, 3, &ctx).is_err());
}

#[test]
fn compares_numbers_as_the_game_numbers_the_comparisons() {
    assert_eq!(compare(50, 49, 1), Ok(true));
    assert_eq!(compare(49, 50, 2), Ok(true));
    assert_eq!(compare(50, 50, 3), Ok(true));
    assert_eq!(compare(50, 50, 4), Ok(true));
    assert_eq!(compare(50, 50, 5), Ok(true));
    assert_eq!(compare(51, 50, 6), Ok(true));
    assert!(compare(1, 1, 7).is_err());
}

#[test]
fn a_caller_that_did_not_look_gets_an_unknown_with_the_same_guess() {
    let looked = player();
    let blind = PlayerContext::default();
    let quest = vec![(CND_CONDITIONAL_ID, Value::Ref(5))];
    assert_eq!(one(KIND_COMPLETED_QUEST, quest.clone(), &looked), NO);
    let fields = joined(1, vec![test(KIND_COMPLETED_QUEST, quest)]);
    let answer = answer_in(&Made::default(), &fields, &blind);
    assert!(!answer.holds && answer.unknown.is_some());
    for (kind, items) in [
        (KIND_LEVEL, vec![]),
        (KIND_FACTION, vec![]),
        (KIND_AREA, vec![]),
        (KIND_DISCIPLINE, vec![]),
        (KIND_FORCE_ALIGNMENT, vec![]),
        (KIND_ITEM_RATING, vec![]),
        (KIND_RESTING, vec![]),
        (KIND_WALKING, vec![]),
        (KIND_CAN_ADD_STYLE, vec![]),
        (KIND_HAS_STYLE, vec![]),
        (KIND_LEVEL_LOWERED, vec![]),
        (KIND_APARTMENT_OWNER, vec![]),
        (KIND_PHASE_TYPE, vec![]),
        (KIND_SUMMONED_COMPANION, vec![]),
        (KIND_SUMMONED_ROLE, vec![]),
    ] {
        assert_eq!(one(kind, items, &blind), None, "kind {kind}");
    }
}

#[test]
fn tests_missions_by_their_kind() {
    let mut ctx = player();
    ctx.completed_quests.push(1);
    ctx.active_quests.insert(2, 3);
    let of = |kind, quest| one(kind, vec![(CND_CONDITIONAL_ID, Value::Ref(quest))], &ctx);
    assert_eq!(of(KIND_COMPLETED_QUEST, 1), YES);
    assert_eq!(of(KIND_COMPLETED_QUEST, 2), NO);
    assert_eq!(of(KIND_ON_QUEST, 2), YES);
    assert_eq!(of(KIND_ON_QUEST, 1), NO);
    assert_eq!(of(KIND_QUEST_ELIGIBLE, 1), None);
    let count = |op, n| {
        let items = vec![
            (CND_ACTIVE_QUESTS, Value::Int(n)),
            (known::CND_LEVEL_OP, Value::Enum(op)),
        ];
        one(KIND_ACTIVE_QUEST_COUNT, items, &ctx)
    };
    assert_eq!(count(2, 25), YES);
    assert_eq!(count(5, 25), NO);
}

/// A variable of a quest, as a record names it: by the quest's text id.
const TEXT: u64 = 0x0011_cbeb_0000_0000;
const QUEST: u64 = 0xe000_1234_5678_9abc;

fn log_id(n: u64) -> u64 {
    QUEST << 16 | n
}

fn variable(n: u64, rest: Vec<(u64, Value)>) -> Vec<(u64, Value)> {
    let mut items = vec![(CND_GLOBAL_VARIABLE_ID, Value::Ref(TEXT | n))];
    items.extend(rest);
    items
}

#[test]
fn a_left_out_value_is_false_and_a_left_out_comparison_is_not_equal() {
    let records = Made {
        quests: HashMap::from([(TEXT, QUEST)]),
        ..Default::default()
    };
    let equals = (CND_GLOBAL_VARIABLE_COMPARISON, Value::Enum(4));
    let truth = (CND_GLOBAL_VARIABLE_BOOLEAN_VALUE, Value::Bool(true));
    let of = |items, ctx: &PlayerContext| one_in(&records, KIND_GLOBAL_VARIABLE, items, ctx);
    let completed = qst::QUEST_TERM_COMPLETED;
    let not_done = || variable(completed, vec![equals.clone()]);
    let done = || variable(completed, vec![equals.clone(), truth.clone()]);
    let differs = || variable(completed, vec![truth.clone()]);

    let mut ctx = player();
    assert_eq!(of(not_done(), &ctx), YES);
    assert_eq!(of(done(), &ctx), NO);
    assert_eq!(of(differs(), &ctx), YES);
    ctx.completed_quests.push(QUEST);
    assert_eq!(of(not_done(), &ctx), NO);
    assert_eq!(of(done(), &ctx), YES);
    assert_eq!(of(differs(), &ctx), NO);

    // A number the log holds.
    let at_least = |n| {
        variable(
            0x75,
            vec![
                (CND_GLOBAL_VARIABLE_COMPARISON, Value::Enum(5)),
                (CND_GLOBAL_VARIABLE_INTEGER_VALUE, Value::Int(n)),
            ],
        )
    };
    ctx.quest_variables.insert(log_id(0x75), 3);
    assert_eq!(of(at_least(3), &ctx), YES);
    assert_eq!(of(at_least(4), &ctx), NO);

    let eligible = variable(qst::QUEST_TERM_ELIGIBLE, vec![equals, truth]);
    assert_eq!(of(eligible, &ctx), None);
}

#[test]
fn compares_a_variable_with_another_one() {
    let records = Made {
        quests: HashMap::from([(TEXT, QUEST)]),
        ..Default::default()
    };
    let items = || {
        variable(
            0x75,
            vec![
                (CND_GLOBAL_VARIABLE_COMPARISON, Value::Enum(4)),
                (CND_GLOBAL_VARIABLE_WITH_VARIABLE, Value::Bool(true)),
                (
                    CND_GLOBAL_VARIABLE_VARIABLE_ID,
                    Value::Int((TEXT | 0x76) as i64),
                ),
            ],
        )
    };
    let mut ctx = player();
    ctx.quest_variables.insert(log_id(0x75), 2);
    assert_eq!(one_in(&records, KIND_GLOBAL_VARIABLE, items(), &ctx), NO);
    ctx.quest_variables.insert(log_id(0x76), 2);
    assert_eq!(one_in(&records, KIND_GLOBAL_VARIABLE, items(), &ctx), YES);
}

#[test]
fn a_missions_text_id_becomes_its_record() {
    let records = Made {
        quests: HashMap::from([(TEXT, QUEST)]),
        ..Default::default()
    };
    assert_eq!(log_variable_id(TEXT | 7, &records), log_id(7));
    assert_eq!(log_variable_id(0x99 << 32 | 7, &records), 0x99 << 32 | 7);
}

#[test]
fn works_out_whether_a_mission_is_held_or_done() {
    let quest = |n: u64| 0xe000_0000_0000_0000 | n;
    let mut ctx = player();
    ctx.active_quests.insert(quest(0x10), 3);
    ctx.completed_quests.push(quest(0x20));
    let value = |ctx: &PlayerContext, n: u64, term: u64| ctx.quest_variable(n << 16 | term);
    let terms = [1, 2, 5];
    assert_eq!(
        terms.map(|t| value(&ctx, 0x10, t)),
        [Some(1), Some(0), Some(0)]
    );
    assert_eq!(
        terms.map(|t| value(&ctx, 0x20, t)),
        [Some(0), Some(1), Some(0)]
    );
    assert_eq!(
        terms.map(|t| value(&ctx, 0x30, t)),
        [Some(0), Some(0), Some(1)]
    );
    assert_eq!(value(&ctx, 0x20, 117), None, "nothing set it");
    ctx.quest_variables.insert(0x20 << 16 | 117, 1);
    assert_eq!(value(&ctx, 0x20, 117), Some(1));
}

#[test]
fn tests_the_side_and_the_side_for_now() {
    // As `cnd.global.is_imp` stores it.
    let imperial = |extra: Vec<(u64, Value)>| {
        let mut items = vec![(
            known::CND_OF_FACTION,
            Value::Int(-1_855_280_666_668_608_219),
        )];
        items.extend(extra);
        items
    };
    let mut ctx = PlayerContext {
        faction: Some(faction_id(true)),
        ..player()
    };
    let for_now = || imperial(vec![(CND_OF_FACTION_USE_CURRENT, Value::Bool(true))]);
    assert_eq!(one(KIND_FACTION, imperial(vec![]), &ctx), NO);
    assert_eq!(one(KIND_FACTION, for_now(), &ctx), NO);
    ctx.current_faction = Some(faction_id(false));
    assert_eq!(one(KIND_FACTION, imperial(vec![]), &ctx), NO);
    assert_eq!(one(KIND_FACTION, for_now(), &ctx), YES);
    ctx.faction = Some(faction_id(false));
    assert_eq!(one(KIND_FACTION, imperial(vec![]), &ctx), YES);
}

#[test]
fn tests_class_style_and_discipline() {
    let ctx = PlayerContext {
        class_id: Some(10),
        advanced_class_id: Some(20),
        discipline_id: Some(30),
        combat_styles: Some(vec![20, 21]),
        can_add_style: Some(false),
        ..player()
    };
    let class = |id| vec![(known::CND_OF_CLASS_CLASSES, map(&[id, 99]))];
    assert_eq!(one(KIND_CLASS, class(10), &ctx), YES);
    assert_eq!(one(KIND_CLASS, class(11), &ctx), NO);
    let mut both = class(10);
    both.push((known::CND_OF_CLASS_ADV_CLASSES, map(&[21])));
    assert_eq!(one(KIND_CLASS, both, &ctx), NO);
    let from = vec![(CND_OF_CLASS_COMBAT_CLASSES, map(&[10]))];
    assert_eq!(one(KIND_CLASS, from, &ctx), None);
    for kind in [KIND_DISCIPLINE, KIND_LOOT_DISCIPLINE] {
        let of = |id| vec![(known::CND_DISCIPLINE_ID, Value::Ref(id))];
        assert_eq!(one(kind, of(30), &ctx), YES);
        assert_eq!(one(kind, of(31), &ctx), NO);
        assert_eq!(one(kind, vec![], &ctx), NO);
    }
    let style = |id| vec![(CND_TARGET_ADVANCED_CLASS, Value::Ref(id))];
    assert_eq!(one(KIND_HAS_STYLE, style(21), &ctx), YES);
    assert_eq!(one(KIND_HAS_STYLE, style(22), &ctx), NO);
    assert_eq!(one(KIND_CAN_ADD_STYLE, vec![], &ctx), NO);
}

#[test]
fn names_class_records_as_the_game_does() {
    assert_eq!(class_record("jedi_consular"), "class.pc.jedi_wizard");
    assert_eq!(class_record("class.pc.spy"), "class.pc.spy");
    assert_eq!(class_record("agent"), "class.pc.spy");
    assert_eq!(style_record("sage"), "class.pc.advanced.force_wizard");
    assert_eq!(style_record("guardian"), "class.pc.advanced.guardian");
}

#[test]
fn tests_the_level_and_whether_the_area_lowers_it() {
    let ctx = PlayerContext {
        level_lowered: Some(true),
        ..player()
    };
    let level = |n| {
        vec![
            (known::CND_TARGET_LEVEL, Value::Int(n)),
            (known::CND_LEVEL_OP, Value::Enum(5)),
        ]
    };
    assert_eq!(one(KIND_LEVEL, level(50), &ctx), YES);
    assert_eq!(one(KIND_LEVEL, level(51), &ctx), NO);
    assert_eq!(one(KIND_LEVEL_LOWERED, vec![], &ctx), YES);
}

#[test]
fn tests_alignment_with_its_own_comparisons() {
    let of = |points, op: Option<i64>, target: Option<i64>| {
        let mut items = Vec::new();
        items.extend(op.map(|n| (CND_FORCE_ALIGNMENT_COMPARISON, Value::Enum(n))));
        items.extend(target.map(|n| (CND_FORCE_ALIGNMENT_VALUE, Value::Int(n))));
        let ctx = PlayerContext {
            alignment: Some(points),
            ..player()
        };
        one(KIND_FORCE_ALIGNMENT, items, &ctx)
    };
    // `cnd.global.alignment_dark_any` leaves out both: darker than 0.
    assert_eq!(of(-1, None, None), YES);
    assert_eq!(of(0, None, None), NO);
    assert_eq!(of(2000, Some(4), Some(2000)), YES);
    assert_eq!(of(1999, Some(4), Some(2000)), NO);
    assert_eq!(of(2000, Some(5), Some(2000)), NO);
    assert_eq!(of(-4000, Some(2), Some(-4000)), YES);
    assert_eq!(of(0, Some(3), None), YES);
}

#[test]
fn tests_companions_by_contact_and_by_spec() {
    const CONTACT: u64 = 0x3001;
    const SPEC: u64 = 0x3002;
    const OTHER: u64 = 0x3003;
    let records = Made::default().with(
        CONTACT,
        "nco.kira",
        fields_from(vec![(CONTACT_NPC_SPEC, Value::Ref(SPEC))]),
    );
    let mut ctx = player();
    let of = |kind, items, ctx: &PlayerContext| one_in(&records, kind, items, ctx);
    let named = |id| vec![(known::CND_SUMMONED_COMPANION_ID, Value::Ref(id))];
    let had = |id| vec![(CND_HAS_CONTACT_ID, Value::Ref(id))];
    let active = |id| vec![(CND_CONDITIONAL_ID, Value::Ref(id))];

    // `cnd.global.companion_summoned` names nobody and means anybody.
    assert_eq!(of(KIND_SUMMONED_COMPANION, vec![], &ctx), NO);
    assert_eq!(of(KIND_HAS_CONTACT, had(CONTACT), &ctx), NO);

    ctx.summoned_companion_id = Some(SPEC);
    ctx.companion_role = Some(Role::Heal);
    ctx.unlocked_contacts.push(SPEC);
    ctx.contact_influence.insert(SPEC, 12_500);
    assert_eq!(of(KIND_SUMMONED_COMPANION, vec![], &ctx), YES);
    assert_eq!(of(KIND_SUMMONED_COMPANION, named(CONTACT), &ctx), YES);
    assert_eq!(of(KIND_SUMMONED_COMPANION, named(OTHER), &ctx), NO);
    assert_eq!(of(KIND_ACTIVE_COMPANION, active(CONTACT), &ctx), YES);
    assert_eq!(of(KIND_ACTIVE_COMPANION, active(OTHER), &ctx), NO);
    assert_eq!(of(KIND_HAS_CONTACT, had(CONTACT), &ctx), YES);
    assert_eq!(of(KIND_HAS_CONTACT, had(OTHER), &ctx), NO);
    for kind in [KIND_SUMMONED_ROLE, KIND_ACTIVE_ROLE] {
        let role = |n| vec![(CND_TARGET_ROLE, Value::Enum(n))];
        assert_eq!(of(kind, role(2), &ctx), YES);
        assert_eq!(of(kind, role(3), &ctx), NO);
    }

    let influence = |id, op, n| {
        vec![
            (CND_INFLUENCE_CONTACT_ID, Value::Ref(id)),
            (CND_INFLUENCE_COMPARISON, Value::Enum(op)),
            (CND_INFLUENCE_VALUE, Value::Int(n)),
        ]
    };
    assert_eq!(of(KIND_INFLUENCE, influence(CONTACT, 5, 10_000), &ctx), YES);
    assert_eq!(of(KIND_INFLUENCE, influence(CONTACT, 2, 10_000), &ctx), NO);
    assert_eq!(of(KIND_INFLUENCE, influence(OTHER, 2, 10_000), &ctx), YES);
    let more_than_other = vec![
        (CND_INFLUENCE_CONTACT_ID, Value::Ref(CONTACT)),
        (CND_INFLUENCE_COMPARE_CONTACT_ID, Value::Ref(OTHER)),
        (CND_INFLUENCE_COMPARISON, Value::Enum(6)),
    ];
    assert_eq!(of(KIND_INFLUENCE, more_than_other, &ctx), YES);

    let status = |id, statuses: &[i64]| {
        let list = statuses.iter().map(|n| Value::Enum(*n)).collect();
        vec![
            (CND_CONTACT_STATUS_CONTACT_ID, Value::Ref(id)),
            (CND_CONTACT_STATUS_STATUSES, Value::List(list)),
        ]
    };
    assert_eq!(of(KIND_CONTACT_STATUS, status(CONTACT, &[6, 7]), &ctx), YES);
    assert_eq!(of(KIND_CONTACT_STATUS, status(CONTACT, &[3, 9]), &ctx), NO);
    assert_eq!(of(KIND_CONTACT_STATUS, status(CONTACT, &[5]), &ctx), None);
    assert_eq!(of(KIND_CONTACT_STATUS, status(OTHER, &[6, 7]), &ctx), NO);
    // A companion the player does not have may be hidden, dead or known.
    assert_eq!(of(KIND_CONTACT_STATUS, status(OTHER, &[3]), &ctx), None);
}

#[test]
fn tests_items_worn_carried_and_on_the_companion() {
    let ctx = PlayerContext {
        equipped_items: vec![1],
        inventory_items: vec![2],
        companion_items: vec![3],
        ..player()
    };
    let item = |id, count, extra: Vec<(u64, Value)>| {
        let mut items = vec![(
            known::CND_HAS_ITEMS,
            Value::Map(vec![(Value::Ref(id), Value::Int(count))]),
        )];
        items.extend(extra);
        items
    };
    let worn = || vec![(known::CND_HAS_ITEMS_EQUIPPED, Value::Bool(true))];
    let companion = || vec![(CND_HAS_ITEM_TARGET, Value::Enum(2))];
    assert_eq!(one(KIND_HAS_ITEMS, item(1, 1, worn()), &ctx), YES);
    assert_eq!(one(KIND_HAS_ITEMS, item(2, 1, worn()), &ctx), NO);
    assert_eq!(one(KIND_HAS_ITEMS, item(2, 1, vec![]), &ctx), YES);
    assert_eq!(one(KIND_HAS_ITEMS, item(3, 1, vec![]), &ctx), NO);
    assert_eq!(one(KIND_HAS_ITEMS, item(3, 1, companion()), &ctx), YES);
    assert_eq!(one(KIND_HAS_ITEMS, item(1, 1, companion()), &ctx), NO);
    // How many the player has is not kept here, but none is less than five.
    assert_eq!(one(KIND_HAS_ITEMS, item(2, 5, vec![]), &ctx), None);
    assert_eq!(one(KIND_HAS_ITEMS, item(9, 5, vec![]), &ctx), NO);
    assert_eq!(one(KIND_HAS_ITEMS, vec![], &ctx), None);

    let records = Made::default()
        .with(1, "itm.worn", fields_from(vec![]))
        .with(2, "itm.carried", fields_from(vec![]));
    let by_name = PlayerContext {
        equipped_item_names: vec!["itm.worn".into()],
        inventory_item_names: vec!["itm.carried".into()],
        ..player()
    };
    let of = |items| one_in(&records, KIND_HAS_ITEMS, items, &by_name);
    assert_eq!(of(item(1, 1, worn())), YES);
    assert_eq!(of(item(2, 1, worn())), NO);
    assert_eq!(of(item(2, 1, vec![])), YES);
    assert_eq!(of(item(3, 1, vec![])), NO);
    assert_eq!(of(item(2, 5, vec![])), None);
    let counted = PlayerContext {
        item_counts: HashMap::from([("itm.carried".into(), 5)]),
        ..by_name.clone()
    };
    let of = |items| one_in(&records, KIND_HAS_ITEMS, items, &counted);
    assert_eq!(of(item(2, 5, vec![])), YES);
    assert_eq!(of(item(2, 6, vec![])), NO);

    let rated = PlayerContext {
        item_rating: Some(330),
        ..player()
    };
    let rating = vec![
        (CND_ITEM_RATING, Value::Int(328)),
        (CND_ITEM_RATING_OP, Value::Enum(5)),
    ];
    assert_eq!(one(KIND_ITEM_RATING, rating, &rated), YES);
}

#[test]
fn tests_abilities_the_kit_can_hold() {
    let records = Made::default()
        .with(1, "abl.agent.skill.x", fields_from(vec![]))
        .with(2, "abl.racials.twilek.social", fields_from(vec![]));
    let mut ctx = player();
    let ability = |id| vec![(known::CND_ABILITY_ID, Value::Ref(id))];
    let talent = |id| vec![(CND_TALENT_ID, Value::Ref(id))];
    assert_eq!(one_in(&records, KIND_ABILITY, ability(1), &ctx), NO);
    assert_eq!(one_in(&records, KIND_TALENT, talent(3), &ctx), NO);
    assert_eq!(one_in(&records, KIND_ABILITY, ability(2), &ctx), None);
    ctx.abilities = vec![1, 3];
    assert_eq!(one_in(&records, KIND_ABILITY, ability(1), &ctx), YES);
    assert_eq!(one_in(&records, KIND_TALENT, talent(3), &ctx), YES);
    // The simulation names an ability by the hash of its record's name.
    ctx.abilities = vec![play::rotation::ability("abl.agent.skill.x").0];
    assert_eq!(one_in(&records, KIND_ABILITY, ability(1), &ctx), YES);
}

#[test]
fn a_status_a_script_gave_answers_for_the_contact() {
    let of = |statuses: &[i64], ctx: &PlayerContext| {
        let list = statuses.iter().map(|n| Value::Enum(*n)).collect();
        one(
            KIND_CONTACT_STATUS,
            vec![
                (CND_CONTACT_STATUS_CONTACT_ID, Value::Ref(1)),
                (CND_CONTACT_STATUS_STATUSES, Value::List(list)),
            ],
            ctx,
        )
    };
    assert_eq!(of(&[9], &player()), None);
    let at = |status: &str| PlayerContext {
        contact_statuses: HashMap::from([(1, contact_status_number(status).unwrap())]),
        ..player()
    };
    assert_eq!(of(&[9], &at("cntAllianceStatus_Dead")), YES);
    assert_eq!(of(&[2], &at("cntAllianceStatus_Dead")), NO);
    assert_eq!(of(&[3, 9, 2], &at("cntAllianceStatus_Hidden")), YES);
    assert_eq!(contact_status_number("cntAllianceStatus_Alert"), None);
}

#[test]
fn tests_effects_by_ability_and_by_tag() {
    let records = Made::default()
        .with(1, "abl.dynamic_events.carrying", fields_from(vec![]))
        .with(2, "abl.dynamic_events.other", fields_from(vec![]));
    let ctx = PlayerContext {
        effects: vec![play::rotation::ability("abl.dynamic_events.carrying").0],
        effect_tags: vec![-77],
        ..player()
    };
    let tag = |n| {
        vec![(
            CND_WITH_EFFECT_TAGS,
            Value::Map(vec![(Value::Int(n), Value::Bool(true))]),
        )]
    };
    for kind in [KIND_WITH_EFFECT, KIND_OBSERVABLE_EFFECT] {
        let by = |id| vec![(CND_WITH_EFFECT_EFFECTS, map(&[id]))];
        assert_eq!(one_in(&records, kind, by(1), &ctx), YES);
        assert_eq!(one_in(&records, kind, by(2), &ctx), NO);
        assert_eq!(one_in(&records, kind, tag(-77), &ctx), YES);
        assert_eq!(one_in(&records, kind, tag(5), &ctx), NO);
        assert_eq!(one_in(&records, kind, vec![], &ctx), None);
    }
}

#[test]
fn tests_the_area_and_what_kind_of_place_it_is() {
    let at = |area| PlayerContext {
        area_id: Some(area),
        ..player()
    };
    let planet = at(4_611_686_027_681_070_173);
    let flashpoint = at(4_611_686_033_507_370_314);
    let operation = at(4_611_686_096_259_570_491);
    let stronghold = at(4_611_686_301_174_784_000);

    let here = vec![(known::CND_AREA_ID, Value::Ref(4_611_686_027_681_070_173))];
    assert_eq!(one(KIND_AREA, here.clone(), &planet), YES);
    assert_eq!(one(KIND_AREA, here, &stronghold), NO);

    let phase = |n| vec![(CND_PHASE_TYPE, Value::Enum(n))];
    assert_eq!(one(KIND_PHASE_TYPE, phase(4), &flashpoint), YES);
    assert_eq!(one(KIND_PHASE_TYPE, phase(7), &operation), YES);
    assert_eq!(one(KIND_PHASE_TYPE, phase(12), &stronghold), YES);
    assert_eq!(one(KIND_PHASE_TYPE, phase(12), &planet), NO);
    assert_eq!(one(KIND_PHASE_TYPE, phase(1), &planet), None);

    let difficulty = |n| vec![(CND_FLASHPOINT_DIFFICULTY, Value::Enum(n))];
    assert_eq!(
        one(KIND_FLASHPOINT_DIFFICULTY, difficulty(3), &flashpoint),
        YES
    );
    assert_eq!(one(KIND_FLASHPOINT_DIFFICULTY, difficulty(3), &planet), NO);
    // The player is always alone, so "solo only" holds in a flashpoint too.
    assert_eq!(
        one(KIND_FLASHPOINT_DIFFICULTY, difficulty(4), &flashpoint),
        YES
    );
    assert_eq!(one(KIND_FLASHPOINT_DIFFICULTY, difficulty(4), &planet), NO);
    assert_eq!(
        one(KIND_FLASHPOINT_DIFFICULTY, difficulty(2), &flashpoint),
        NO
    );
    // "Veteran" is the default, so its record leaves the difficulty out.
    assert_eq!(one(KIND_FLASHPOINT_DIFFICULTY, vec![], &flashpoint), NO);
    let raid = |n| vec![(CND_RAID_DIFFICULTY, Value::Int(n))];
    assert_eq!(one(KIND_RAID_DIFFICULTY, raid(1), &operation), YES);
    assert_eq!(one(KIND_RAID_DIFFICULTY, raid(2), &operation), NO);

    let key = |n| vec![(CND_APARTMENT_ACCESS, Value::Enum(n))];
    assert_eq!(one(KIND_APARTMENT_KEY, key(2), &stronghold), YES);
    assert_eq!(one(KIND_APARTMENT_KEY, key(3), &stronghold), NO);
    assert_eq!(one(KIND_APARTMENT_KEY, key(2), &planet), NO);
    assert_eq!(one(KIND_APARTMENT_OWNER, vec![], &stronghold), YES);
    assert_eq!(one(KIND_APARTMENT_OWNER, vec![], &planet), NO);
    assert_eq!(one(KIND_GUILD_APARTMENT, vec![], &stronghold), NO);
}

#[test]
fn tests_the_players_state() {
    let ctx = PlayerContext {
        walking: Some(true),
        resting: Some(false),
        ..player()
    };
    assert_eq!(one(KIND_WALKING, vec![], &ctx), YES);
    assert_eq!(one(KIND_RESTING, vec![], &ctx), NO);
}

#[test]
fn tests_world_events_by_name() {
    let records = Made::default().with(1, "wev.rakghoul_alderaan", fields_from(vec![]));
    let event = || vec![(CND_WEV_EVENT_ID, Value::Ref(1))];
    let mut ctx = player();
    assert_eq!(one_in(&records, KIND_WORLD_EVENT, event(), &ctx), NO);
    ctx.active_world_events.push("Rakghoul_Alderaan".into());
    assert_eq!(one_in(&records, KIND_WORLD_EVENT, event(), &ctx), YES);
}

#[test]
fn tests_dates_and_the_day_of_the_week() {
    // The moment the record that opens Ossus holds. 6 is "later than".
    let date = |op| {
        vec![
            (CND_TARGET_DATE_TIME, Value::Time(12_991_809_775_000)),
            (CND_IS_DATE_TIME_OP, Value::Enum(op)),
        ]
    };
    assert_eq!(one(KIND_DATE_TIME, date(6), &player()), YES);
    assert_eq!(one(KIND_DATE_TIME, date(2), &player()), NO);
    // 1 January 1970 was a Thursday, which `cnd.utility.day.thursday` calls 5.
    assert_eq!(day_of_the_week(EPOCH_1601_MS), 5);
    assert_eq!(day_of_the_week(EPOCH_1601_MS + 3 * 86_400_000), 1);
    let today = day_of_the_week(now_ms_since_1601());
    let is = |n| vec![(CND_DAY_OF_THE_WEEK, Value::Int(n))];
    let other = today % 7 + 1;
    // The day may turn between the two readings of the clock.
    let answers = (
        one(KIND_DAY_OF_THE_WEEK, is(today), &player()),
        one(KIND_DAY_OF_THE_WEEK, is(other), &player()),
    );
    assert!(matches!(answers, (YES, NO) | (NO, YES)));
}

#[test]
fn answers_what_openhero_has_only_one_answer_for() {
    let ctx = player();
    let of = |kind, items| one(kind, items, &ctx);
    let choice = |field, n| vec![(field, Value::Enum(n))];
    // `cnd.ventures.veteran.*` ask for a challenge character at veteran.
    assert_eq!(of(KIND_CHARACTER_TYPE, vec![]), YES);
    assert_eq!(of(KIND_CHARACTER_TYPE, choice(CND_CHARACTER_TYPE, 2)), NO);
    let content = |n| {
        vec![
            (CND_CONDITIONAL_INTEGER, Value::Int(n)),
            (CND_CONDITIONAL_COMPARISON_OP, Value::Enum(4)),
        ]
    };
    assert_eq!(of(KIND_CONTENT_DIFFICULTY, content(2)), NO);
    assert_eq!(of(KIND_CONTENT_DIFFICULTY, content(1)), YES);

    assert_eq!(
        of(KIND_SUBSCRIPTION, choice(CND_SUBSCRIPTION_LEVEL, 3)),
        YES
    );
    assert_eq!(of(KIND_SUBSCRIPTION, vec![]), NO);
    assert_eq!(of(KIND_PAID_PERMISSION, vec![]), YES);
    let entitled = |n| vec![(CND_ENTITLEMENT, Value::Int(n))];
    assert_eq!(of(KIND_ENTITLEMENT, entitled(1942)), YES);
    assert_eq!(of(KIND_ENTITLEMENT, entitled(1925)), NO);
    assert_eq!(of(KIND_AREA_FOCUS, choice(CND_AREA_FOCUS, 2)), YES);
    assert_eq!(of(KIND_AREA_FOCUS, choice(CND_AREA_FOCUS, 3)), NO);
    assert_eq!(of(KIND_LANGUAGE, choice(CND_CLIENT_LANGUAGE, 2)), YES);
    assert_eq!(of(KIND_WARZONE_TEAM, choice(CND_WARZONE_TEAM, 2)), NO);
    assert_eq!(
        of(KIND_ACTIVITY_HIGHLIGHT, choice(CND_ACTIVITY_TYPE, 4)),
        NO
    );
    let place = |n| {
        vec![
            (CND_BIND_POINT, Value::Int(n)),
            (CND_BIND_POINT_OP, Value::Enum(4)),
        ]
    };
    assert_eq!(of(KIND_BIND_POINT, place(0)), YES);
    assert_eq!(of(KIND_BIND_POINT, place(3)), NO);

    for kind in [
        KIND_TEST_SERVER,
        KIND_STORE_CONNECTED,
        KIND_IS_COMPANION,
        KIND_IS_PET,
        KIND_GROUP_LEADER,
        KIND_IN_GROUP,
        KIND_GROUP_FINDER_QUEUE,
        KIND_GROUP_FINDER_GROUP,
        KIND_GUILD_GROUP,
        KIND_GUILD_LEVEL,
        KIND_GUILD_PERK,
        KIND_IN_GUILD,
        KIND_PVP_CHALLENGE,
        KIND_CONQUEST,
        KIND_CONQUEST_PLANET,
        KIND_CONQUEST_REVIEW,
        KIND_SEASON,
        KIND_SEASON_OBJECTIVE,
        KIND_SEASON_OBJECTIVE_CAP,
        KIND_PVP_SEASON,
        KIND_PVP_SEASON_OBJECTIVE,
        KIND_REPUTATION_CAP,
        KIND_MATCHES_SERVER_ALIGNMENT,
    ] {
        assert_eq!(of(kind, vec![]), NO, "kind {kind}");
    }

    // Ranks nobody can earn yet are 0.
    for (kind, rank, op) in [
        (KIND_REPUTATION, CND_REPUTATION_RANK, CND_REPUTATION_OP),
        (KIND_COMMAND_RANK, CND_COMMAND_RANK, CND_COMMAND_RANK_OP),
        (
            KIND_SERVER_ALIGNMENT,
            CND_SERVER_ALIGNMENT_RANK,
            CND_SERVER_ALIGNMENT_OP,
        ),
        (KIND_GUILD_PERK_TAG, CND_PERK_TAG_COUNT, CND_PERK_TAG_OP),
        (
            KIND_SEASON_LEVEL,
            known::CND_TARGET_LEVEL,
            known::CND_LEVEL_OP,
        ),
    ] {
        let is = |n, o| vec![(rank, Value::Int(n)), (op, Value::Enum(o))];
        assert_eq!(of(kind, is(4, 5)), NO, "kind {kind}");
        assert_eq!(of(kind, is(4, 2)), YES, "kind {kind}");
    }
    assert_eq!(
        of(KIND_VALOR_RANK, vec![(CND_VALOR_RANK, Value::Int(40))]),
        NO
    );
}

/// Every condition the missions, conversations and scripts of the eight
/// starting stories name, on the installed game. A test that is refused there
/// may only be about achievements, about a contact's exact status, or about a
/// mission that could be given. Without an install there is nothing to check.
#[test]
fn the_starting_stories_only_ask_what_can_be_answered() {
    let Some(install) = Install::find().and_then(|p| Install::open(&p).ok()) else {
        eprintln!("skipping: no SWTOR install found");
        return;
    };
    let catalog = PrototypeCatalog::new(&install);
    let records = InstallRecords {
        install: &install,
        catalog: &catalog,
    };

    fn refs(value: &Value, out: &mut HashSet<u64>) {
        match value {
            Value::Ref(id) | Value::Ref2(id) => {
                out.insert(*id);
            }
            Value::List(items) => items.iter().for_each(|v| refs(v, out)),
            Value::Map(entries) => entries.iter().for_each(|(k, v)| {
                refs(k, out);
                refs(v, out);
            }),
            Value::Object(fields) => fields.iter().for_each(|f| refs(&f.value, out)),
            _ => {}
        }
    }

    let mut named = HashSet::new();
    let mut read = 0;
    for prefix in ["qst.location.", "cnv.location.", "hyd.location."] {
        for name in catalog.names_starting_with(prefix) {
            if !name.contains(".class.") {
                continue;
            }
            if let Ok(fields) = catalog.fields_by_name(&install, &name) {
                read += 1;
                fields
                    .fields
                    .iter()
                    .for_each(|f| refs(&f.value, &mut named));
            }
        }
    }
    let ctx = PlayerContext {
        class_id: Some(1),
        advanced_class_id: Some(2),
        discipline_id: Some(3),
        faction: Some(faction_id(true)),
        level: 1,
        level_lowered: Some(false),
        area_id: Some(4_611_686_027_681_070_173),
        item_rating: Some(0),
        alignment: Some(0),
        combat_styles: Some(vec![2]),
        can_add_style: Some(false),
        walking: Some(false),
        resting: Some(false),
        ..player()
    };
    let names = catalog.names_by_ids(&install, named);
    let (mut conditions, mut refused) = (0, Vec::new());
    for id in names
        .iter()
        .filter(|(_, name)| name.starts_with("cnd."))
        .map(|(id, _)| *id)
    {
        conditions += 1;
        if let Err(why) = known_answer(id, &ctx, &records) {
            refused.push(why);
        }
    }
    eprintln!("{read} story records name {conditions} conditions; refused: {refused:#?}");
    assert!(read > 1000 && conditions > 0, "the stories were not found");
    let allowed = ["achievements", "not its status", "could be given"];
    refused.retain(|why| !allowed.iter().any(|part| why.contains(part)));
    assert!(refused.is_empty(), "{refused:#?}");
}
