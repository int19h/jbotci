use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use bityzba_contract_syntax::bityzba_attribute_name;
use syn::parse::Parser;
use walkdir::WalkDir;

const ALLOWED_PLACEHOLDERS: &[(&str, &str)] = &[
    (
        "apps/jbotci/src/mcp/stdio.rs:Active",
        "An active request pairs its ID with its cancellation source.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Job",
        "A job carries one validated ID and untrusted tool parameters.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:ToolReply",
        "The result is serialized with the request ID.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:WorkQueue",
        "Pending and active jobs are managed by the dispatcher.",
    ),
    (
        "apps/jbotci-server/src/lib.rs:CachedEmbeddingError",
        "The wrapper stores any shared search load failure unchanged.",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolEmbeddingLoadError",
        "The shared pointer can hold any error from the search loader.",
    ),
    (
        "crates/jbotci-cll/src/reading_tests.rs:Copies",
        "The test visitor can check any chunk against any source and accumulates independent observations during traversal.",
    ),
    (
        "crates/jbotci-cll/src/word_links.rs:WordLinks",
        "Every table is usable because a missing entry triggers a direct read.",
    ),
    (
        "crates/jbotci-cll/src/word_links.rs:RowLinks",
        "The offset counts source bytes including gaps outside the recorded words.",
    ),
    (
        "crates/jbotci-cll/src/orthography.rs:RowSource",
        "A partial row can contain any text including an empty cell.",
    ),
    (
        "crates/jbotci-cll/src/orthography.rs:RowWriter",
        "A missing offset requests the fallback. Each leaf checks its range against the surface.",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CllWordTags",
        "Each run and literal checks its own contents. A chunk can have any number of either.",
    ),
    (
        "crates/jbotci-cll/src/search.rs:ImportReadings",
        "A chapter can use any set of prepared readings and can contain no examples.",
    ),
    (
        "crates/jbotci-cll/src/reading.rs:Projection",
        "The walker borrows its input and output buffer. Each visit checks its own source range.",
    ),
    (
        "crates/jbotci-morphology/src/lujvo.rs:RealizationWork",
        "A test record of two independent counts, and any pair of counts can occur.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:LookupConverterWork",
        "A test record of independent counts, and any combination of counts can occur.",
    ),
    (
        "crates/jbotci-dictionary/src/stored_key.rs:StoredKeyRef",
        "The private fields are set only by the const constructors, which refuse an empty key.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:Search",
        "The search state borrows its parts from one request, and they have no further constraint.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:SearchRun",
        "A test record: any search can find a word or not, after any number of refusals and placements.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:PlannedInput",
        "The ordinal is the index of the planned input in the request, and any plan can come from it.",
    ),
    (
        "crates/jbotci-ui/src/diagnostics/overlay.rs:OverlayBucket",
        "The three lists are independent. Their bounds depend on the event arena.",
    ),
    (
        "crates/jbotci-ui/src/diagnostics/overlay.rs:OverlayEvent",
        "The link points into the event arena. A single event does not own that arena.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:WordRegionGuard",
        "The guard closes the frame that it opened when it drops.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:WordStartGuard",
        "The guard borrows its region and clears the unfinished entry when it drops.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/reader.rs:NameLayoutId",
        "The start and the index are a key. Only the search that holds the proposals at that start can relate them.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/reader.rs:RefuseBodies",
        "A test policy: any list of bodies can be refused.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/reader.rs:NamePathGuard",
        "The guard holds the exclusive path borrow and removes its last piece when it drops.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:IndicatorQuery",
        "The source position and the shared letter offset are keys in different coordinates.",
    ),
    (
        "crates/jbotci-morphology/src/segment/nucleus.rs:StressMemo",
        "The tables memoize the stress walk, which computes every stored entry.",
    ),
    (
        "crates/jbotci-morphology/tests/recognition_generator.rs:Random",
        "Every state of the generator is valid.",
    ),
    (
        "crates/jbotci-morphology/src/segment/nucleus.rs:IndexedNuclei",
        "The private constructors own or borrow the text before the table is created.",
    ),
    (
        "crates/jbotci-morphology/src/segment/reference_checks.rs:ReferenceCheck",
        "The guard restores the reference check flag when it drops.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:LujvoReference",
        "The private search owns its failed positions and path and borrows the failure record.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:ReferenceWords",
        "The scope flag and the separate reference answers can change independently.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:ReferenceWordScope",
        "The guard clears the flag that it set when it drops.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:CandidateBacking",
        "The candidate type validates the text and the test guard tracks its allocation.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_payload.rs:PayloadCounts",
        "The three measurements are independent counts.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_payload.rs:PayloadAllocation",
        "The guard owns the counts that it adds and removes.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests/matrix.rs:Family",
        "The table selects a generator, its optional decorations, and the reader to call.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:RecognitionWorkCount",
        "The count has one field, and any total is a valid count.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:WorkSnapshot",
        "The snapshot records independent counts from one request.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:MatrixCapacity",
        "The generator assigns the bounds for source positions and recognition windows.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:RecognitionStorage",
        "The text fixes the region, and each table checks its query bounds.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:ConstructionScope",
        "The guard clears the test counter when it drops and stores no data.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Tail",
        "The cache key and the evaluator keep each nucleus and its continuation inside the word.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Trial",
        "The caller checks the endpoint against the active tail bounds before using the trial.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Unfinished",
        "The evaluator associates this continuation with the child key it must read.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Witness",
        "The private form constructor supplies the bounds and a completed form from this cache.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_shape.rs:ShapeIndex",
        "Each entry holds a shape query and its completed event inside the cache owner.",
    ),
    (
        "crates/jbotci-budget/src/work_counter.rs:WorkCounterGuard",
        "The test guard saves a validated CounterState and restores it on drop.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:ParserWorkBudget",
        "Each field is an optional cap. None leaves that counter open, and any combination of caps is a valid budget.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:ParserWorkRun",
        "The closure result has its own type, and ParserWork already checks the three counts. Any pair is a valid run record.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:RecoveryWork",
        "Every field is an independent nonnegative measurement collected during one parser-work scope.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:RecoveryWorkRun",
        "The closure result has its own type, and RecoveryWork already checks every measurement field. Any pair is a valid run record.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:AcceptedConstructionTraceCheckpoint",
        "The four vector lengths independently snapshot the parser trace stacks for checkpoint rewind.",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:SeparateBudgetCompletion",
        "The completion value and the two stage records have no further relation. ParserWork already checks each count.",
    ),
    (
        "crates/jbotci-interrupt/src/clock.rs:SystemClock",
        "The OS clock adapter holds no state.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:TokioClock",
        "Any captured Tokio handle identifies a source of time.",
    ),
    (
        "apps/jbotci-server/src/failure.rs:Detail",
        "The formatter accepts either panic information or no panic information.",
    ),
    (
        "apps/jbotci-server/src/discord/transport.rs:DiscordSender",
        "The sender holds its HTTP client and can hold a script in tests.",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:DeadlineScript",
        "The script records requests and holds optional response gates. Any sequence is valid.",
    ),
    (
        "apps/jbotci-server/src/embedding_tests.rs:FixtureService",
        "The fixture uses a validated model key and a nonzero backend dimension. Any index path can produce a normal load error.",
    ),
    (
        "apps/jbotci-server/src/embedding_tests.rs:UnitBackend",
        "NonZeroUsize enforces positive dimensions. The call counter accepts any usize and has no relation to the dimension count.",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingSearchPaths",
        "Each optional path selects an explicit location or the environment default. Missing locations are reported by the loader.",
    ),
    (
        "apps/jbotci-server/src/stub_failure.rs:StubFailures",
        "The slot is a shared list of handler failure texts. Any list is valid.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_inventory.rs:PackFileInventory",
        "The filesystem supplies the entries, and any set of protected paths is valid.",
    ),
    (
        "crates/jbotci-embeddings/src/client_corpus.rs:VerifiedCorpus",
        "LoadedCorpus enforces vector shape and item counts. The private constructor supplies identity and byte proofs, with no additional field relation.",
    ),
    (
        "crates/jbotci-embeddings/src/setup_tests.rs:PackServer",
        "The fixture owns socket and thread resources. A missing worker is a valid stopped state, and cleanup accepts it.",
    ),
    (
        "crates/jbotci-embeddings/src/setup_tests.rs:PackProgress",
        "The fixture stores accept readiness, requests, response start, write stalls, and the worker result in one record. Any combination is a valid test observation.",
    ),
    (
        "crates/jbotci-embeddings/src/setup_tests.rs:AlwaysInterrupt",
        "The reader returns an interrupt on every read. The call count accepts any usize and has no second field.",
    ),
    (
        "crates/jbotci-embeddings/src/setup_tests.rs:ResetOnce",
        "The reader returns a connection reset on every read. The call count accepts any usize and has no second field.",
    ),
    (
        "crates/jbotci-test-helpers/src/stub_io.rs:StopThenInterrupt",
        "The reader/writer sets the stop flag and returns an interrupt. The call count accepts any usize and has no relation to the flag.",
    ),
    (
        "crates/jbotci-test-helpers/src/stub_io.rs:StopOnceChild",
        "The stop attempt and wait outcome are separate observations. A child can exit before any stop signal.",
    ),
    (
        "crates/jbotci-test-helpers/src/stub_io.rs:InterruptedChild",
        "The fixture tracks the wait, poll, and signal calls independently. The real status arrives in its blocking wait.",
    ),
    (
        "crates/jbotci-test-helpers/src/stub_io.rs:HangFlag",
        "The stop flag and the wake condvar have no further relation. Either stop value is a valid state.",
    ),
    (
        "crates/jbotci-test-helpers/src/stub_io.rs:HangWatch",
        "The watch holds the stop flag and an optional wall-clock thread. A missing thread is a valid stopped state.",
    ),
    (
        "crates/jbotci-embeddings/src/setup_tests.rs:LatePackBytes",
        "The reader or writer pauses once and then returns one scripted result. The pause and the payload are test controls.",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:AttachmentText",
        "The serializer borrows any list of already validated attachments.",
    ),
    (
        "crates/jbotci-output/src/json.rs:MorphologyProjection",
        "Any slice of validated morphology words can be serialized.",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:MorphologyErrorConstructor",
        "The wrapper gives its validated error projection a fixed constructor key.",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:ExpectedMorphologyError",
        "Any morphology error has an expected-text projection.",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:MorphologyExpectation",
        "Any morphology error has a fixed or borrowed diagnostic description.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:BlockedWrite",
        "Any duplex stream and notification signal define a valid blocked test transport.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:OneConnection",
        "The test listener accepts its one stream or remains pending after acceptance.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:OperationDeadline",
        "Any absolute time is a valid deadline, including one that already expired.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:DegradedRouteOnlyPage",
        "A route-only page served after a failed computation is a degraded answer and carries no extra state.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:ScriptedProbeRead",
        "The read script, the part cursor, and the interrupt flag are test controls. The test checks the bytes that the probe kept.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:ScriptedProbeWrite",
        "The write script, the step cursor, and the captured bytes are test controls. The test checks the captured bytes after the probe.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:PendingAfterByte",
        "The probe writes one byte into the shared buffer and then stays pending. The test checks that buffer after the time limit.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:PendingAfterRead",
        "The probe returns its bytes and then stays pending. The started flag and the sent flag are test controls.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:AdmissionCancellation",
        "The source and the deadline sleeper are one admission. A clear flag and a set flag are both valid, and dropping the value does not change the flag.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:OnceText",
        "The test tracks how often a text value is serialized.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:TextBudget",
        "The budget and failure flag describe any serialization attempt.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:TextValue",
        "The borrowed value and its budget have no further data constraint.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:TextSerializer",
        "The serializer carries the budget through each nested value.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:TextCompound",
        "The compound serializer carries the same budget as its nested values.",
    ),
    (
        "apps/jbotci-server/src/memory.rs:AllocationPrefix",
        "The owner pointer is null for uncharged blocks or references a live BudgetAccount.",
    ),
    (
        "apps/jbotci-server/src/memory.rs:ReservePause",
        "Each barrier belongs to one test account and has a fixed party count.",
    ),
    (
        "apps/jbotci-server/src/memory.rs:BudgetAccount",
        "The limits, locked counters, stop state, and cancellation source are independently valid.",
    ),
    (
        "apps/jbotci-server/src/memory.rs:ScopeRestore",
        "The closure retains the account Arc while the private guard restores the previous owner on drop.",
    ),
    (
        "apps/jbotci-server/src/memory.rs:UnchargedRestore",
        "any previous account pointer, null or not, is a valid value to put back on this thread",
    ),
    (
        "apps/jbotci-server/src/memory.rs:CountingAllocator",
        "The stateless allocator delegates storage to System and charges the current account.",
    ),
    (
        "apps/jbotci-server/src/memory.rs:ReservePauseHandle",
        "The handle owns one account pause and clears that same pause on drop.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ProbeBatch",
        "The guard owns the current receiver, queued receivers, and collected results until they are returned or restored.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ProbeRegistry",
        "The registry retains pending receivers and completed samples until a call returns them.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:MemoryProbe",
        "The probe handle reads final samples from one execution.",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:PreparedResult",
        "The prepared message and its typed tool status come from the production preparation path.",
    ),
    (
        "apps/jbotci-server/src/discord/assemble.rs:PreparationProbe",
        "The observation records the account immediately before and after body encoding.",
    ),
    (
        "apps/jbotci-server/src/discord/mod.rs:DiscordMemoryProbe",
        "A Discord sizing row carries an optional quiescent snapshot, its tool status, and encoding observations.",
    ),
    (
        "apps/jbotci-server/src/discord/mod.rs:DiscordProbeRequest",
        "A recorded Discord request carries its method and encoded body.",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ProbeScript",
        "The scripted sender records each Discord request for its probe.",
    ),
    (
        "apps/jbotci-server/src/main.rs:MeasurementRow",
        "Each probe row records one request, dialect, format, and any observed response or peak.",
    ),
    (
        "apps/jbotci-server/src/main.rs:MeasurementSelection",
        "A selected sizing row identifies a fixture, dialect mode, and observed peak.",
    ),
    (
        "apps/jbotci-server/src/main.rs:OverAligned",
        "The over-aligned test block accepts every byte pattern.",
    ),
    (
        "apps/jbotci-server/src/main.rs:ProbeResponse",
        "A probe may carry an account snapshot, any HTTP status, and an optional public error code.",
    ),
    (
        "apps/jbotci-server/src/main.rs:ResourceUsage",
        "A process CPU duration and peak RSS sample can take any representable value.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:StructuredToolError",
        "The envelope borrows an error detail without another constraint.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:ToolErrorDetail",
        "Any borrowed code and message can be serialized as an error detail.",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:DictionaryCardLimitError",
        "The error carries an already validated positive entry limit.",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:JsonRef",
        "Each borrowed value retains its own constraints during serialization.",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:AttachmentUrl",
        "The attachment name is already validated.",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:AttachmentEntry",
        "Every index and validated attachment name can form an encoded attachment entry.",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:AttachmentEntries",
        "The borrowed slice can contain any validated attachment requests.",
    ),
    (
        "apps/jbotci-server/src/discord/assemble.rs:DeliveryKeepalive",
        "Optional admission and interaction owners can be retained independently.",
    ),
    (
        "crates/jbotci-budget/src/bytes.rs:CountingWriter",
        "A shared validated budget bounds the byte count without storing output.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:Connection",
        "The connection owns synchronized delivery state.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:DeliveryState",
        "The registered deadlines and timer state allow every transition, including an empty registry.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:Registration",
        "A deadline registration retains its owning connection until the response frames are released.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:DeadlineListener",
        "The listener wraps an already bound TCP listener.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:DeadlineStream",
        "The TCP stream carries the delivery registry for its connection.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:DeliveredBytes",
        "A byte frame retains its registered deadline through transport ownership.",
    ),
    (
        "apps/jbotci-server/src/delivery.rs:DeliveryBody",
        "The response body shares its deadline registration with each yielded frame.",
    ),
    (
        "crates/jbotci-budget/src/text.rs:TextScope",
        "A validated byte limit and a shared failure flag have no further constraint.",
    ),
    (
        "crates/jbotci-budget/src/text.rs:TextBuffer",
        "An optional text piece and its scope allow every buffer state, including a closed buffer.",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolExecutionLimits",
        "Each operation limit is validated by its own type and every combination is valid.",
    ),
    (
        "apps/jbotci-server/src/work.rs:CompletedWork",
        "The completed value keeps its lease until the value is handed off or discarded.",
    ),
    (
        "apps/jbotci-server/src/work.rs:AdmittedCompletion",
        "The completed value keeps its lease and its admission until the value is handed off or discarded.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ChargedValue",
        "Test memory charge of any size that releases its own bytes when it drops.",
    ),
    (
        "crates/jbotci-budget/src/bytes.rs:BudgetedWriter",
        "A writer is closed or owns a buffer with validated bounds. A panic closes it.",
    ),
    (
        "crates/jbotci-budget/src/lib.rs:RenderLimits",
        "Each byte limit is already validated and every pair is valid.",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:SvgBudget",
        "The validated byte counter and a latched failure flag have no additional data constraint.",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CompletedOperation",
        "The completed outcome retains its acquired context until response delivery ends.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:ToolContent",
        "A borrowed tool payload is valid in every serializer state.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:EncodedImage",
        "Any borrowed byte slice can be encoded as base64.",
    ),
    (
        "apps/jbotci-server/src/mcp.rs:ToolEnvelope",
        "The envelope borrows a request identifier and a typed tool result.",
    ),
    (
        "apps/jbotci-server/src/lib.rs:AdmittedEmbeddingJob",
        "A native job owns the admitted context that keeps its computation slot alive.",
    ),
    (
        "apps/jbotci-server/src/mcp.rs:ToolResult",
        "A tool result pairs a protocol value with optional admission ownership.",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:AdmittedOperationContext",
        "The operation carries its existing context and an acquired admission lease.",
    ),
    (
        "crates/jbotci-budget/src/bytes.rs:AccountedString",
        "The impl invariant requires a tracked reservation to cover capacity; an untracked boundary string owns none. Clones and growth reserve before allocation.",
    ),
    (
        "crates/jbotci-output/src/diagnostics.rs:AllocationCounter",
        "The test-only allocator has no fields; each thread's largest requested layout is measurement state.",
    ),
    (
        "crates/jbotci-budget/src/bytes.rs:OutputBudget",
        "The shared state carries the byte limit and counter invariant.",
    ),
    (
        "crates/jbotci-budget/src/bytes.rs:OutputLimitError",
        "The error carries an already validated byte limit.",
    ),
    (
        "crates/jbotci-budget/src/bytes.rs:ChargeGuard",
        "Each guard belongs to one account, and its operations maintain the byte count.",
    ),
    (
        "crates/jbotci-budget/src/capacity.rs:CapacityReservation",
        "The reservation owns one capacity root and the byte count from its reservation.",
    ),
    (
        "crates/jbotci-budget/src/capacity.rs:CapacityReservationError",
        "The unit error reports capacity accounting overflow.",
    ),
    (
        "crates/jbotci-budget/src/capacity.rs:CapacityRoot",
        "The root tracks the current and peak atomic capacity counts.",
    ),
    (
        "crates/jbotci-budget/src/capacity.rs:CapacitySnapshot",
        "The snapshot samples the current counter and then the peak counter. Concurrent updates can occur between the loads.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:JsonOutput",
        "The body and text guard retain their own charges with no additional field relation.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:TextDisplay",
        "The borrowed value and budget have no further data constraint.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:ThreeWrites",
        "The test display borrows one write counter.",
    ),
    (
        "crates/jbotci-budget/src/json_text.rs:Writer",
        "The formatter and budget borrows have no further data constraint.",
    ),
    (
        "crates/jbotci-budget/src/request.rs:RequestOutput",
        "The accounts, capacity root, and text failure state form one request.",
    ),
    (
        "crates/jbotci-budget/src/text.rs:PanicDisplay",
        "The test value has no state and always panics when formatted.",
    ),
    (
        "crates/jbotci-budget/src/text.rs:ThreeChunks",
        "The test display has no state and writes two chunks.",
    ),
    (
        "crates/jbotci-output/src/measurement.rs:ProjectionCounts",
        "The four test counters accept every independent usize count.",
    ),
    (
        "crates/jbotci-output/src/styled.rs:EscapedWidth",
        "The counter holds the escaped display width measured so far.",
    ),
    (
        "crates/jbotci-output/src/styled.rs:StyledSerializer",
        "The writer, color flag, cancellation token, and current style describe any serialization position.",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:StopAfterFirstAtom",
        "The test counter accepts every usize and stops after the first atom.",
    ),
    (
        "crates/jbotci-syntax/tests/closing_words.rs:Closer",
        "a position and two names of the syntax model; the test compares each of them with an exact value",
    ),
    (
        "crates/jbotci-syntax/tests/closing_words.rs:Projection",
        "test-only state of a walk over a validated tree; empty and partial states are valid",
    ),
    (
        "crates/jbotci-syntax/tests/closing_words.rs:Row",
        "constant test data; the test compares each field with the result for its text",
    ),
    (
        "crates/jbotci-syntax/tests/i_boundary.rs:Boundaries",
        "Test collections borrow valid nodes from one immutable tree. Empty and partial collections are valid traversal states.",
    ),
    (
        "crates/jbotci-syntax/tests/jai_atoms.rs:PlacementVisitor",
        "test-only independent collections of borrowed validated nodes; every combination, including empty or partial traversal state, is valid, while completed placement relationships are asserted by the test",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:PageControl",
        "a page button carries an instruction only: any revision and any positive page are a question the message answers",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:ModalHeader",
        "modal custom-id header pairs a tool, revision and initiator with no cross-field constraint",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:SourceDigest",
        "eight digest bytes; every value is a valid digest",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:FileComponent",
        "file component wraps one validated attachment name",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:InvalidAttachmentName",
        "error carries the rejected name text",
    ),
    (
        "apps/jbotci-server/src/discord/dedupe.rs:DeliveryTicket",
        "a handle pairing the registry with an admitted id; the registry state carries the invariants",
    ),
    (
        "apps/jbotci-server/src/discord/dedupe.rs:RecentInteractions",
        "wrapper around a mutex whose inner set carries the invariant",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:CommandInteraction",
        "what a slash-command interaction carries; the identifiers are validated types and the data is Discord's own payload",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ComponentInteraction",
        "what a button interaction carries; the identifiers are validated types and the message is Discord's own payload",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:FakeDiscord",
        "test double: a local Discord that records what it was asked",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:FakeState",
        "test double state: the message it holds and the requests it saw",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ModalSubmitInteraction",
        "what a form submission carries; the identifiers are validated types and the data is Discord's own payload",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:Retained",
        "what running work holds onto: a delivery ticket and a message lock, each already valid by its own construction; there is no relation between them to state",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:Target",
        "the application and token a message is read and written through, both validated types",
    ),
    (
        "apps/jbotci-server/src/discord/locks.rs:Entry",
        "lock entry pairs a mutex with an interest count; zero interest is reclaimed by the registry, so every count is valid while stored",
    ),
    (
        "apps/jbotci-server/src/discord/locks.rs:InterestGuard",
        "RAII handle pairing a registry with the message id whose interest it releases",
    ),
    (
        "apps/jbotci-server/src/discord/locks.rs:MessageGuard",
        "guard pairs an owned mutex guard with the registry it releases into",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:Submission",
        "the values one submission carried, keyed by control; whether a value belongs to its control is decided when the request is read, against that form schema",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:GentufaOutcome",
        "pairs a shared web result with an optional rendered diagram; a diagram exists only when rendering succeeded, which the operation enforces by erroring otherwise",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:JvozbaOutcome",
        "pairs the typed inputs and target with the shared build result or error; every combination is a faithful report",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationContext",
        "borrowed service handles plus a deadline and limits validated by their own types",
    ),
    (
        "apps/jbotci-server/src/discord/present/mod.rs:RenderedResult",
        "presenter output: the status line is its own validated type and every combination of body chunks, diagnostics, notice, attachment text and image is a valid result",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:CuktaOptions",
        "presentation options bag: every combination of its typed choices is a valid request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:CuktaRequest",
        "a book task as the reader stated it: a mode that needs a query may be recorded without one, which is an incomplete task the form finishes, and running it is what requires the query",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:GentufaOptions",
        "presentation options bag: every combination of its typed choices is a valid request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:GentufaRequest",
        "typed request pairs bounded source text with an options bag; every combination is valid",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:GimfihiOptions",
        "presentation options bag: every combination of its typed choices is a valid request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:GimfihiRequest",
        "typed request pairs bounded source text with an options bag; every combination is valid",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:InvalidBuildTag",
        "unit error marker",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:InvalidSnowflake",
        "error carries the rejected text; validating it here would recurse into the snowflake parser",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:JvozbaOptions",
        "presentation options bag: every combination of its typed choices is a valid request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:JvozbaRequest",
        "typed request pairs bounded source text with an options bag; every combination is valid",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:PublishedRequest",
        "publication metadata pairs a typed request with a revision, initiator and build tag; each field is validated by its own type",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:Revision",
        "monotonic counter; every u32 is a valid revision",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:VlackuOptions",
        "presentation options bag; the vlacku page bound is enforced by the owning request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:VlaseiOptions",
        "presentation options bag: every combination of its typed choices is a valid request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:VlaseiRequest",
        "typed request pairs bounded source text with an options bag; every combination is valid",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:VlataiOptions",
        "presentation options bag: every combination of its typed choices is a valid request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:VlackuRequest",
        "typed request pairs bounded source text with an options bag; every combination is valid now that pages are unbounded",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:VlataiRequest",
        "typed request pairs bounded source text with an options bag; every combination is valid",
    ),
    (
        "apps/jbotci-server/src/discord/transport.rs:InvalidInteractionToken",
        "unit error marker",
    ),
    (
        "apps/jbotci-server/src/work.rs:GatedJob",
        "Every start receiver and task handle is a valid submitted test job.",
    ),
    (
        "apps/jbotci-server/src/work.rs:QueueSlot",
        "RAII handle over a lane's waiting counter; it carries no data of its own",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkSnapshot",
        "diagnostic counters; any values are a valid snapshot",
    ),
    (
        "apps/jbotci-server/src/lib.rs:GimfihiSchemaProjection",
        "typed schema test projection delegates validity to its invariant-bearing properties payload",
    ),
    (
        "apps/jbotci-server/src/lib.rs:GimfihiSchemaProperties",
        "typed schema test aggregate delegates constraints to each typed property projection",
    ),
    (
        "apps/jbotci-server/src/lib.rs:Probe",
        "test double: it records only the moment it is dropped, which no state can make invalid",
    ),
    (
        "apps/jbotci-server/src/lib.rs:HealthResponse",
        "health payload is a fixed transport shape",
    ),
    (
        "apps/jbotci-server/src/lib.rs:SalienceSchemaProperties",
        "typed schema test aggregate contains every independently validated numeric salience property",
    ),
    (
        "apps/jbotci-server/src/lib.rs:ToolServices",
        "tool services owns a channel to the dedicated embedding worker thread",
    ),
    (
        "apps/jbotci/src/mcp.rs:JsonRpcMessage",
        "MCP JSON-RPC message DTO intentionally accepts malformed field combinations so protocol errors can be returned",
    ),
    (
        "apps/jbotci/src/benchmark.rs:BenchmarkMeasurement",
        "benchmark measurement is mutable accumulator state bounded by NonZeroUsize and record_iteration contracts",
    ),
    (
        "apps/jbotci/src/benchmark.rs:BenchmarkReport",
        "benchmark report is derived measurement output validated by finish and render contracts",
    ),
    (
        "apps/jbotci/src/benchmark.rs:BenchmarkStatusCounts",
        "benchmark status counts are derived counters updated only from CliStatus",
    ),
    (
        "apps/jbotci/src/benchmark.rs:ProcessResourceDelta",
        "process resource deltas are optional platform measurements with unavailable metrics represented by None",
    ),
    (
        "apps/jbotci/src/benchmark.rs:ProcessResourceUsage",
        "process resource snapshots mirror optional platform APIs with unavailable metrics represented by None",
    ),
    (
        "apps/jbotci/src/benchmark.rs:WallTimeStats",
        "wall-time stats are derived from non-empty iteration measurements by wall_time_stats",
    ),
    (
        "apps/jbotci/src/commands/setup.rs:CliSetupProgressReporter",
        "CLI setup progress reporter owns rendering state derived from the selected progress policy",
    ),
    (
        "apps/jbotci/src/lib.rs:Cli",
        "CLI root delegates input validation to clap",
    ),
    (
        "apps/jbotci/src/lib.rs:CliColorPolicy",
        "resolved color policy is two independent stream decisions",
    ),
    (
        "apps/jbotci/src/lib.rs:CliParsedTraceSpec",
        "trace spec parsing validates level and filter shape before constructing this transport value",
    ),
    (
        "apps/jbotci/src/lib.rs:CliProgressPolicy",
        "CLI progress policy is derived from terminal capability and caller-selected verbosity",
    ),
    (
        "apps/jbotci/src/lib.rs:CuktaInput",
        "CLI cukta input delegates raw mode and target validation to validate_cukta_input",
    ),
    (
        "apps/jbotci/src/lib.rs:GentufaInput",
        "CLI input selector permits stdin, file, and literal text shapes",
    ),
    (
        "apps/jbotci/src/lib.rs:GimfihiInput",
        "gimfihi CLI input is raw clap transport state and is validated by gimfihi_request_from_input",
    ),
    (
        "apps/jbotci/src/lib.rs:JvozbaInput",
        "CLI input selector permits stdin, file, and literal text shapes",
    ),
    (
        "apps/jbotci/src/lib.rs:SetupInput",
        "setup CLI input delegates model and directory validation to setup command execution",
    ),
    (
        "apps/jbotci/src/lib.rs:VlaseiInput",
        "CLI input selector permits stdin, file, and literal text shapes",
    ),
    (
        "apps/jbotci/src/lib.rs:VlataiInput",
        "CLI input selector is validated by clap and vlatai command execution",
    ),
    (
        "apps/jbotci/src/lsp.rs:AnalysisExitGuard",
        "drop hook marks the current analysis failed, and AnalysisIdentity carries the epoch and the generation",
    ),
    (
        "apps/jbotci/src/lsp.rs:CompletionCancellationGuard",
        "completion cancellation guard owns one independently valid shared token and cancels it on drop",
    ),
    (
        "apps/jbotci/src/lsp.rs:ConfirmationVersionGuard",
        "the guard has no fields and restores the confirmation hook version when the test ends",
    ),
    (
        "apps/jbotci/src/lsp/display.rs:DisplayJob",
        "the receiver can observe the result before or after the worker finishes",
    ),
    (
        "apps/jbotci/src/lsp/display.rs:DisplayJobs",
        "each independent display job can be absent, pending, ready or failed",
    ),
    (
        "apps/jbotci/src/lsp.rs:DocumentStore",
        "DocumentTable holds the epoch rule, and the permit pool has no second constraint",
    ),
    (
        "apps/jbotci/src/lsp.rs:FeatureTarget",
        "the address, the checked analysis identity, and the document version are valid in every combination",
    ),
    (
        "apps/jbotci/src/lsp.rs:HeldConfirmation",
        "the test holds one start signal and one release signal, and each channel is valid on its own",
    ),
    (
        "apps/jbotci/src/lsp.rs:InlayInitializationOptions",
        "kind enablement booleans and the independently validated structure-bracket value form accept every typed combination",
    ),
    (
        "apps/jbotci/src/lsp.rs:PendingAnalysis",
        "any task handle and any flag form one pending analysis, and the task reads only that flag",
    ),
    (
        "apps/jbotci/src/lsp.rs:ServerInitializationOptions",
        "the optional current and legacy inlay wire shapes are validated for mutual exclusion during initialization",
    ),
    (
        "apps/jbotci/src/lsp.rs:ServerState",
        "the position encoding is only UTF-8 or UTF-16, and the socket, store, flags, inlay options, time limit, warnings, and publisher accept every value",
    ),
    (
        "apps/jbotci/src/lsp_admission.rs:CancelRemoval",
        "any book, id, and token form a valid drop record",
    ),
    (
        "apps/jbotci/src/lsp_admission.rs:PendingService",
        "test double with an unconstrained call count and a watch",
    ),
    (
        "apps/jbotci/src/lsp_admission.rs:RequestAdmission",
        "request wrapper adds no second constraint, and CancelBook holds the token invariant",
    ),
    (
        "apps/jbotci/src/tool.rs:StringEnumTypeTransform",
        "stateless unit transform; all instances are equivalent so there is no invariant to enforce",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaRequest",
        "shared cukta tool request is API transport state normalized into CuktaInput and validated during execution",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolExecutionContext",
        "tool execution context is constructed only as stateless, borrowed embedding service, or cached embedding error",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaRequest",
        "shared gentufa tool request is API transport state validated by the CLI option validator during execution",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiCommandInput",
        "tool gimfi'i command conversion pairs API transport state with the caller-specific word interpretation mode",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiRequest",
        "shared gimfi'i tool request is API transport state normalized into GimfihiInput and validated during execution",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiSource",
        "MCP gimfi'i source carries free-form language/word/weight fields validated downstream by the gimfi'i engine",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolJvozbaPart",
        "shared jvozba part is API transport state whose value is interpreted according to the closed part-kind enum",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolJvozbaRequest",
        "shared jvozba tool request is API transport state normalized into the CLI source list before composition",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolRenderedOutput",
        "shared tool output is a transport envelope produced by run_tool_command from validated CLI status and byte output",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlackuRequest",
        "shared vlacku tool request is API transport state normalized into explicit dictionary search requests",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlaseiRequest",
        "shared vlasei tool request is API transport state validated by the CLI option validator during execution",
    ),
    (
        "apps/jbotci/tests/lsp.rs:LspClient",
        "protocol test harness permits stdin to become absent during orderly shutdown while ownership of the remaining child handles stays independent",
    ),
    (
        "apps/jbotci/tests/lsp.rs:ServerExit",
        "a test record of any exit status and any stderr text, and the caller checks both",
    ),
    (
        "apps/jbotci/tests/support/cli.rs:BinaryCliRun",
        "The test record holds any child exit status and raw stdout and stderr bytes for assertions.",
    ),
    (
        "apps/jbotci/tests/support/cli.rs:BrokenPipeWriter",
        "The unit test writer holds no state and returns BrokenPipe on every write.",
    ),
    (
        "apps/jbotci/tests/support/cli.rs:CapturedCliRun",
        "test helper records CLI process output after run_cli returns a status",
    ),
    (
        "apps/jbotci/tests/support/test_process.rs:ReaderGuard",
        "socket reader guard closes its input and joins the reader in Drop, and it does not own a child",
    ),
    (
        "apps/jbotci/tests/support/test_process.rs:TestProcess",
        "test process owner reaps its child and joins its readers in Drop, so both states are valid",
    ),
    (
        "apps/jbotci/tests/support/lsp_stdin.rs:StdinWriter",
        "The writer is open, with its job sender and thread, or closed after the join. The process handle stays independent of that state.",
    ),
    (
        "apps/jbotci/tests/support/trace_registry.rs:TraceSample",
        "The sample can contain empty source text. The dialect parser reads any supplied dialect string.",
    ),
    (
        "crates/bityzba/tests/contract_scanner/complete/src/lib.rs:ImplType",
        "contract scanner fixture intentionally contains accepted no-op markers",
    ),
    (
        "crates/bityzba/tests/contract_scanner/complete/src/lib.rs:Marker",
        "contract scanner fixture intentionally contains accepted no-op markers",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:CheapTrueBesideExpensiveInvariant",
        "contract scanner fixture keeps a cheap true invariant beside a real expensive invariant",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:ParserStatePattern",
        "contract scanner fixture keeps a sole true invariant so a struct with no stronger contract stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:RedundantStruct",
        "contract scanner fixture keeps a true invariant beside a real invariant on a struct",
    ),
    (
        "crates/bityzba/tests/contract_scanner/tree_model_positions/src/lib.rs:Broken",
        "contract scanner fixture keeps a true invariant on a tree_model! body that fails to parse",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:MacroSoleTrue",
        "contract scanner fixture keeps a sole true invariant inside tree_model! so a struct with no stronger contract stays accepted",
    ),
    (
        "crates/bityzba/tests/type_invariant.rs:PlainMarker",
        "bityzba fixture covers explicit no-op type markers",
    ),
    (
        "crates/bityzba/tests/ui/fail/dead_code_types.rs:UnusedMarker",
        "the compile-fail fixture tests unused-type warnings on a no-op contract marker",
    ),
    (
        "crates/jbotci-cll/src/import.rs:BlockParseState",
        "private CLL block parse state is a monotonically advanced chapter-local counter",
    ),
    (
        "crates/jbotci-cll/src/import.rs:EmbeddedCllEdition",
        "build-time edition constant is a borrowed carrier whose fields are validated by the generator and revalidated by CllEdition",
    ),
    (
        "crates/jbotci-cll/src/import.rs:EmbeddedCllEditionAncestor",
        "build-time edition ancestor constant is a borrowed carrier revalidated by CllEditionAncestor",
    ),
    (
        "crates/jbotci-cll/src/import.rs:JoinMarkerDecoder",
        "The walker has no fields.",
    ),
    (
        "crates/jbotci-cll/src/import.rs:PendingIndexEntry",
        "pending index entries are private loader intermediates from DocBook indexterm nodes",
    ),
    (
        "crates/jbotci-cll/src/import.rs:SeparatorRequest",
        "private request of a child element for a space before or after its inlines; every flag combination is valid",
    ),
    (
        "crates/jbotci-cll/src/import.rs:SectionParseContext",
        "section parse context is private loader state derived from an already parsed section heading",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:BookMathVisitor",
        "A test visitor that collects formulas; any list of formulas can occur.",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:BlockTextVisitor",
        "block text visitor is private traversal accumulator state",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:ChrestomathyGroupVisitor",
        "chrestomathy grouping visitor is private traversal accumulator state",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:CllLinkTargetCounts",
        "CLL link target counter is private test traversal accumulator state",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:CmavoCellCounts",
        "test counters for one walk of the vendored cmavo tables",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:InlineTextVisitor",
        "inline text visitor is private traversal accumulator state",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:LinkKindCounter",
        "a test visitor that counts one link kind",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:LinkShapeVisitor",
        "a test visitor that collects nested links and book link targets",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:ModelCmavoList",
        "test view of one imported cmavo list. The rows already belong to the loaded site",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:StatusNoteCountVisitor",
        "status note counter is private test traversal accumulator state",
    ),
    (
        "crates/jbotci-cll/src/lib.rs:XmlCmavoCell",
        "test record of one vendored cmavo cell. The tag is the element name and the text is the visible cell text",
    ),
    (
        "crates/jbotci-cll/src/orthography.rs:CllLanguageScope",
        "text in any scope is either Lojban or not; both values are valid",
    ),
    (
        "crates/jbotci-cll/src/orthography.rs:CllTextContext",
        "every orthography can write text in every mode",
    ),
    (
        "crates/jbotci-cll/src/math.rs:MoAttributes",
        "Each attribute is optional and independent; any combination of the known values is valid.",
    ),
    (
        "crates/jbotci-cll/src/quote.rs:QuoteDepth",
        "Any number of enclosing quotations is a valid depth.",
    ),
    (
        "crates/jbotci-cll/src/links.rs:LinkResolution",
        "link resolutions are private loader intermediates derived from the completed anchor index",
    ),
    (
        "crates/jbotci-cll/src/links.rs:LinkResolutionVisitor",
        "link resolution visitor is private traversal accumulator state",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllMetadata",
        "site metadata pairs a validated CllEdition with a chapter count that CllSite already ties to the loaded chapters",
    ),
    (
        "crates/jbotci-cll/src/page_references.rs:CllPageReferenceCollector",
        "The collector holds the names seen so far. A page can name an example that the book does not have, and then resolve returns an error.",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CllSearchMatch",
        "CLL search matches are ranked only by cukta_word_search_matches after target filtering",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CuktaSearchOutput",
        "cukta search output is built by cukta_search from normalized query/count inputs",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CuktaTargetFilter",
        "target filters intentionally preserve all checkbox states before validation/defaulting",
    ),
    (
        "crates/jbotci-cll/src/search.rs:SearchChunkVisitor",
        "search chunk visitor is private traversal accumulator state",
    ),
    (
        "crates/jbotci-diagnostics/src/lib.rs:TraceFailureBranch",
        "branch context and expectation payloads are collected from structured parser metadata",
    ),
    (
        "crates/jbotci-diagnostics/src/lib.rs:TraceRecorderState",
        "recorder state is deliberately mutable; public recorder methods enforce event and limit invariants",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:BadMapper",
        "test-only mapper carries no state beyond call counters",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:BuiltinDialect",
        "builtin dialect table is static data validated by dialect-definition tests",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:CustomDialect",
        "custom dialect definitions are parsed and normalized through dialect resolution helpers",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectDefinition",
        "dialect word entry validity is enforced by CmavoDialectEntry and feature validity by the closed DialectFeature enum",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectError",
        "diagnostic struct carries a human-readable error message",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectSettings",
        "dialect settings are persisted transport state normalized by import/export helpers",
    ),
    (
        "crates/jbotci-dictionary-data/build.rs:GeneratedLujvoEntry",
        "generated lujvo entries are build-script intermediates created from morphology-backed decomposition and checked through Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary-data/build.rs:GeneratedLujvoSegment",
        "generated lujvo segments are build-script intermediates created from validated morphology parts and checked through Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary-data/build.rs:GeneratedSoundEntry",
        "generated sound entries are build-script intermediates created from standard IPA tokenization and checked through Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary-data/src/lib.rs:DictionarySnapshotMetadata",
        "embedded snapshot metadata is generated from validated build metadata and checked by dictionary-data tests",
    ),
    (
        "crates/jbotci-dictionary/src/compounds.rs:CmavoSequenceIndexEntry",
        "private static slice fields are constructed only by a const constructor checking key length, nonempty components and ordered targets; Dictionary::validate checks canonical keys and target attestation against morphology",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:ImportedDictionary",
        "raw Lensisku import shape is validated at parse and fixture-import boundaries",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:ImportedDictionaryUser",
        "raw Lensisku user metadata preserves upstream scalar shape",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:ImportedKeyword",
        "raw Lensisku keyword metadata preserves upstream scalar shape",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:LensiskuRow",
        "verbatim Lensisku export row; into_entry checks rafsi standing before it becomes an entry",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DefinitionId",
        "Lensisku definition ids are opaque upstream identifiers",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:Dictionary",
        "dictionary-wide validity is checked by validate and the expensive impl invariant",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryEntry",
        "dictionary entry field consistency is checked by Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryLujvoEntry",
        "borrowed lujvo index entries are static generated data validated against dictionary entries and segment structure",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryLujvoSegment",
        "borrowed lujvo index segments are static generated data validated as part of the dictionary-wide lujvo index",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryLujvoSource",
        "Dictionary::validate checks that the index and word identify the same entry",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryPatternEntry",
        "borrowed pattern index entries are static generated data validated against dictionary entries and normalized key generation",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionarySoundEntry",
        "borrowed sound index entries are static generated data validated against dictionary entries and token tables",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryUser",
        "dictionary user metadata preserves upstream scalar shape",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:EntryIndex",
        "entry index bounds are slice-relative and checked at lookup use sites",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:Keyword",
        "keyword text is upstream dictionary data normalized by import generation",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:OwnedPatternIndexEntry",
        "owned pattern index entries are produced by build_owned_indexes",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:OwnedRafsiIndexEntry",
        "owned index entry is produced from non-empty BTreeMap buckets",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:OwnedWordIndexEntry",
        "owned index entry is produced from non-empty BTreeMap buckets",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:Rafsi",
        "rafsi text is upstream dictionary data normalized by import generation",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiIndexEntry",
        "borrowed index entry is generated from owned validated buckets",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiIndexTarget",
        "target combines an index with a closed rafsi provenance enum",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiMatch",
        "lookup match delegates validity to the borrowed dictionary entry",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RawSelmaho",
        "selmaho text is upstream dictionary data normalized by import generation",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:Score",
        "Lensisku score is an opaque upstream ranking value",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:WordIndexEntry",
        "borrowed index entry is generated from owned validated buckets",
    ),
    (
        "crates/jbotci-embedding-inputs/src/lib.rs:EmbeddingInputCorpus",
        "browser/native embedding corpus DTO is generated from embedded dictionary and CLL data immediately before JSON serialization",
    ),
    (
        "crates/jbotci-embedding-inputs/src/lib.rs:EmbeddingInputCorpusDto",
        "raw corpus deserialization accepts all field combinations so conversion can return precise typed validation errors",
    ),
    (
        "crates/jbotci-embedding-inputs/src/lib.rs:EmbeddingInputDocument",
        "browser/native embedding document DTO is generated from v0-parity embedding input builders",
    ),
    (
        "crates/jbotci-embedding-inputs/src/lib.rs:EmbeddingInputDocumentDto",
        "raw document deserialization accepts all field combinations so conversion can recompute and validate every fingerprint",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CheckpointFailureBackend",
        "test controls select a checkpoint write failure and have no constraints between fields",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CllEmbeddingItem",
        "CLL embedding item rows are generated from embedded CLL search chunk order",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:ContentHashBackend",
        "the test counter accepts any nonnegative number of completed embedding calls",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CorpusManifest",
        "corpus manifests are generated from validated item files and vector shards",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CorpusRowCounts",
        "report counters are independent nonnegative values. the report supplies the corpus total",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:DictionaryEmbeddingItem",
        "dictionary embedding item rows are generated from embedded dictionary entry order",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:DictionarySemanticHit",
        "dictionary semantic hits are produced by joining vector hits to generated item rows",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingBuildRow",
        "embedding build rows are constructed immediately from hashed corpus inputs and consumed within one pack build",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingCatalog",
        "embedding catalog is a static transport manifest written by setup",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingCatalogModel",
        "embedding catalog model rows are written by setup after pack validation",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingModelSpec",
        "embedding model specs are fixed catalog records created by model_spec",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingPackManifest",
        "embedding pack manifests are generated after all corpus shards are written and validated",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingRuntime",
        "embedding runtime entries are fixed manifest transport metadata",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:FailingBackend",
        "failing backend is a test-only fixture whose fields are controlled by individual tests",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:FakeBackend",
        "test fake backend is constrained by test construction and used only for fixture packs",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:LoadedCorpusCacheKey",
        "loaded corpus cache keys are assembled from validated manifest and shard metadata before lookup",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativeBuildProvenance",
        "builder labels and versions are free text. no combination changes vector compatibility",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativeF2LlmModel",
        "native F2LLM model rows are fixed catalog entries projected into EmbeddingModelSpec",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativePartialBuildCheckpoint",
        "native partial checkpoint compatibility is validated against model and corpus metadata before reuse",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativePartialCorpus",
        "native partial corpus state is a resumable checkpoint DTO validated with its checkpoint before reuse",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativePartialShard",
        "native partial shard metadata is validated against shard files and expected row ranges before reuse",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativeVectorSpaceKey",
        "a serialized identity can name any release. native load boundaries require the current key before they accept vectors",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:QueryEmbedding",
        "query embeddings are produced by backend implementations and normalized before search",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:ReusablePackRows",
        "native incremental rebuild cache is loaded only from a compatible previously validated pack",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:ReusableVectorRows",
        "native incremental rebuild rows are loaded from a previously validated pack and keyed by stored input hashes",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupOptions",
        "embedding setup options are validated by model lookup and path resolution",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgress",
        "embedding setup progress is transport state produced by setup phases and consumed for display",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupReport",
        "embedding setup reports are returned only after pack construction or validated reuse",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:TestModelEndpointGuard",
        "Drop joins the scripted download thread and clears the test endpoint. A real invariant cannot wrap a type that implements Drop.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:VectorShardManifest",
        "vector shard manifests are generated from written shard files and SHA-256 checks",
    ),
    (
        "crates/jbotci-embeddings/src/native.rs:NativeEmbeddingSearchService",
        "native embedding search service owns validated manifest and backend state from setup",
    ),
    (
        "crates/jbotci-embeddings/src/native.rs:NativeLlamaEmbeddingBackend",
        "native backend fields are produced by llama.cpp model/context initialization",
    ),
    (
        "crates/jbotci-embeddings/src/native.rs:OwnedLlamaContext",
        "owned llama context validity is enforced by its private constructor, drop order, and unsafe lifetime safety contract",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ObjectSafeSources",
        "unit test source has no state; it exists only to prove the two async source traits remain separately object safe",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/core.rs:AddedTokenMatch",
        "a validated literal token and a byte offset; the function postcondition relates the offset to the source text",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/core.rs:AddedTokenSpec",
        "raw tokenizer metadata accepts all field values so the loader can reject unsupported rules and invalid token contents",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/core.rs:SpecialTokens",
        "F2LLM special token ids are external tokenizer metadata interpreted by the tokenizer",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/core.rs:TokenizerArtifact",
        "F2LLM tokenizer artifacts are external manifest DTOs validated while loading the runtime",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ObjectSafeProgressSink",
        "unit test progress sink has no state; it exists only to prove async fallible progress remains object safe",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:GpuErrorScopes",
        "WebGPU error-scope guards are opaque RAII tokens with validity enforced by wgpu",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:VectorBuffer",
        "WebGPU vector buffers are constructed by runtime buffer allocation helpers",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:WebGpuRuntime",
        "WebGPU runtime owns mutable caches and transient buffers whose validity is maintained by its fallible methods",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:GentufaCompoundNonApplication",
        "a typed rejection reason can accompany any caller-relative specification index",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:PreparedCompound",
        "owned donor accumulators are filled during descent and drained at the validated insertion anchor; each collection can independently be empty during this transition, while member coverage and width are checked by prepare_compound before rewriting",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:BlockCollapseFrame",
        "private block-collapse traversal frame; stack sequencing, not the field tuple itself, enforces traversal balance",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:BlockTemp",
        "temporary block color state is consumed inside the layout builder before transport output",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedBlockCollector",
        "transient Gentufa block-collector walk state whose frame stack, root slot, and id cursor are constrained by walk phase rather than by any snapshot predicate: the enter/exit frame contracts own stack depth and top-frame kind, push_payload accepts a second top-level payload only when it is empty, and the id cursor starts at the syntax index node count and is handed out and saturatingly incremented by allocate_id; validity is maintained by those transitions rather than by any predicate over one snapshot, and the blocks it emits are audited by the jbotci-gentufa block-layout tests and the gentufa-brackets/tree/json fixture facets",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedBlockPayload",
        "push-only Gentufa payload accumulator whose source_range is maintained as a function of its contents rather than chosen independently: push_node, push_leaf_part, and extend merge each pushed child span and leaf-part range into it, and the chain exit recomputes it from the flattened children; the merged spans are audited by the jbotci-gentufa leaf-part depth, chain-split, and morphology-leaf block tests",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedFieldFrame",
        "open Gentufa field frame pairing an optional generated field name with its accumulating payload; every pairing occurs mid-walk and field ordering is audited by the jbotci-gentufa block tests and the gentufa-tree fixture facet",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedNodeFrame",
        "open Gentufa node frame whose allocated node id, reference markers, and accumulating payload are independently valid and whose constructor label is nonempty for every frame that exists: enter_node_frame is the only construction site and requires a nonempty label, nothing mutates it afterwards, and generated_block_tree_node_from_frame re-checks it when the frame is consumed; the frame stays a plain mutable frame because the collector accumulates into payload through &mut while it is open, and labels and markers are audited by syntax_constructor_labels_degrade_to_non_empty_text, the jbotci-gentufa block tests, and the gentufa fixture facets",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GentufaBlockAnnotation",
        "block annotations are projected from dictionary search results before layout decoration",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GentufaBlockOptions",
        "block options are independent presentation controls with typed phoneme rendering options",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceMarker",
        "reference markers are renderer annotations derived from semantic reference analysis",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceMarkerKeyParseError",
        "The error has no data. It says only that a text is not a marker key.",
    ),
    (
        "crates/jbotci-github-markdown/src/lib.rs:GithubTextBuffer",
        "Any string is valid pending literal text.",
    ),
    (
        "crates/jbotci-github-markdown/src/lib.rs:GithubLinePosition",
        "two independent facts about the text written before; a text can start a line under a line with text, or continue a line with no text yet, so every combination is valid",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:EmbeddedGentufaFonts",
        "embedded font provider is a zero-sized access point for compile-time font bytes",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaFontData",
        "font byte slices are supplied by embedded native assets or validated browser fetches",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaSvgOptions",
        "SVG options are independent presentation controls with a caller-provided title",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:ReferenceStackBottoms",
        "reference stack bottoms are derived renderer layout measurements checked by reference sizing tests",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:SvgAttribute",
        "typed SVG DOM attributes are escaped during serialization before parser handoff",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:SvgDocument",
        "typed SVG document validity is delegated to the root element and parser round-trip tests",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:SvgElement",
        "typed SVG element validity is constrained by the closed SvgTag enum and serializer tests",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:TextMeasureStyleKey",
        "text measurement cache keys are direct value tuples over closed role/orthography selectors",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:TextMeasurer",
        "text measurer owns a usvg font database and cache populated through measurement calls",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:TextSize",
        "text sizes are produced by usvg bounding boxes and checked by focused renderer tests",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiCandidate",
        "gimfihi candidates are generated only after morphology validation and scoring",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiOutput",
        "gimfihi output is assembled by compose_gismu from validated candidates and sources",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiRequest",
        "gimfihi request is a CLI/web transport envelope validated by compose_gismu",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiSourceInput",
        "gimfihi source input is raw CLI/web transport state validated by resolve_sources",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GismuCollision",
        "collision payloads are produced by dictionary-backed collision checks",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GismuScoreScratch",
        "gimfihi scoring scratch is mutable work storage rebuilt by each scoring helper before use",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:LcsScratch",
        "LCS scratch rows are mutable work storage whose temporary lengths are controlled by longest_common_subsequence_len_chars",
    ),
    (
        "crates/jbotci-interrupt/src/lib.rs:CancellationToken",
        "Both states of the shared flag are valid. The owner decides when the flag becomes set.",
    ),
    (
        "crates/jbotci-interrupt/src/process.rs:StuckChild",
        "The model stores a kill error, a kill count, a poll count, an optional status, a group id, a group-signal count, and an optional group argument. Any combination is a valid test control.",
    ),
    (
        "crates/jbotci-interrupt/src/lib.rs:CancellationSource",
        "The source is the owner of one flag. A clear flag and a set flag are both valid owners.",
    ),
    (
        "crates/jbotci-interrupt/src/lib.rs:Interrupted",
        "The value has no fields. It names one cancelled computation.",
    ),
    (
        "crates/jbotci-interrupt/src/stage.rs:ObserverGuard",
        "The guard pops its observer from the thread-local observer stack when it drops.",
    ),
    (
        "crates/jbotci-interrupt/src/stage.rs:StageGuard",
        "With cancellation_test_hook enabled, the Drop guard holds its optional StageRegistration; without the hook it holds no state. StageRegistration carries its own invariant and StageGuard::drop removes its exact entry by id.",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:CompletionCancellationToken",
        "completion cancellation token is a shared atomic flag whose only valid state transition is enforced by cancel",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:CompletionDocumentWords",
        "completion_document_words checks that names are a subset of the words",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:CompletionEvidence",
        "the visitor adds independent evidence about the cursor, and the cut validates its own span",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:CompletionWordCollector",
        "the visitor selects a touching word and records quote scope for one cursor",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:LeafWordCollector",
        "the test visitor collects validated word references",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:NodeFrame",
        "private mutable traversal frame; node balance and constructor validity are enforced by TreeContextCollector enter and exit contracts",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:RecoveredSkippedTokenVisitor",
        "private recursive-walker accumulator; text-depth balance is enforced by walk_text and the generated walker",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:RecoveredTreeContextVisitor",
        "private TreeVisitor adapter whose state validity is delegated to TreeContextCollector traversal contracts",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:SequenceFrame",
        "private mutable traversal frame; suffix-token state and bounds are populated atomically by TreeContextCollector",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:SkippedAnchor",
        "private derived anchor record produced only after a skipped-token span and restart point have both been observed",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:SkippedTextFrame",
        "private skipped-token traversal frame whose temporary boundary state is normalized before an anchor is emitted",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:TextFrame",
        "private mutable traversal frame; nesting depth and statement starts are assigned by ordered tree events",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:TextRecord",
        "private completed traversal record derived from a bounded text node before restart selection",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:TreeContextCollector",
        "private TreeVisitor accumulator; cut bounds and stack balance are enforced by its constructor and traversal method contracts",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion/tree_context.rs:ValidTreeContextVisitor",
        "private TreeVisitor adapter whose state validity is delegated to TreeContextCollector traversal contracts",
    ),
    (
        "crates/jbotci-ide/src/snapshot/inlays.rs:InlayOptions",
        "the three kind toggles and independently validated structure profile accept every typed combination",
    ),
    (
        "crates/jbotci-ide/src/snapshot/inlays.rs:StructureBracketInlayOptions",
        "structure enablement and the independently validated decoration profile accept every typed combination",
    ),
    (
        "crates/jbotci-ide/src/snapshot/structure_inlays.rs:RawBracketsOptions",
        "raw-brackets depth and construct-filter settings are independent and every typed combination is valid",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:JointObservations",
        "Each field records a different possible outcome. A joint can have any combination of outcomes across candidate spellings.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:ErasureWordsCase",
        "Test data keeps source text and expected words independent. The test assertion compares their parsed result.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:Segmenter",
        "segmenter is mutable parser state whose invariants are algorithm-local",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:SourceChar",
        "the segmenter constructor sets each byte position and comma run end",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:SourcePosition",
        "the source query checks how positions relate to the input and to each other",
    ),
    (
        "crates/jbotci-morphology/src/segment/heads.rs:Eligibility",
        "each validated point accepts either head kind",
    ),
    (
        "crates/jbotci-morphology/src/segment/heads.rs:HeadMemo",
        "the tables store independent head results",
    ),
    (
        "crates/jbotci-morphology/src/segment/lujvo_paths.rs:Continuation",
        "the caller records which endpoint to use when the child returns",
    ),
    (
        "crates/jbotci-morphology/src/segment/lujvo_paths.rs:LujvoPaths",
        "the arena owns the paths that the parse table can reference",
    ),
    (
        "crates/jbotci-morphology/src/segment/lujvo_paths.rs:ParseMemo",
        "a subtree records its best failure even if it finds a path",
    ),
    (
        "crates/jbotci-morphology/src/segment/lujvo_paths.rs:PathId",
        "the ID belongs to the arena that creates it",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi_prefix.rs:RafsiPrefixMemo",
        "the tables store independent results for the selected edge, landing, and prefix",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:MorphologyOptions",
        "compiled dialect entry validity is enforced by CompiledDialectDefinition and other fields are independent parser options",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:PhonemeRenderOptions",
        "render options are independent booleans with no cross-field invariant",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:NormalizationError",
        "normalization error records an arbitrary rejected source character and its source index",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:PronunciationChar",
        "pronunciation annotation pairs original and derived chars inside the strict syllabifier; constructors enforce valid annotated values",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:SourceInsertion",
        "The insertion holds one character boundary, which the range mapper checks against the source.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:SyllableFlags",
        "one index stores two independent syllable flags, and every pair of bools is a valid result",
    ),
    (
        "crates/jbotci-morphology/src/segment/nucleus.rs:StressPath",
        "any stress position can occur with or without the last diphthong consuming the next letter",
    ),
    (
        "crates/jbotci-morphology/src/segment/nucleus.rs:StressPaths",
        "the array type fixes one path for each pair of lookahead decisions",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:CacheSlotAccount",
        "slot counter stored beside the recognizer cache, and every u64 is a valid stored count",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:FuhivlaHeadQuery",
        "each validated span accepts either head policy",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:FuhivlaShapeQuery",
        "each validated span accepts either y policy",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:LujvoQuery",
        "each validated span accepts either initial rafsi state",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:MorphologyRecognitionCache",
        "the text owner fixes the region, and each table validates its query bounds",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:RecognitionPos",
        "the recognition query checks each position against its text and other bounds",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:Evaluation",
        "the evaluator uses this local state to record the active key and the waiting parents",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:ForwardMemo",
        "the table records the state of each key independently",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:Pending",
        "a suspended frame holds a key and the data for its next step",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_ranges.rs:Counts",
        "the range index builds the prefix counts from the text in order",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_cache.rs:RecognitionSlotPeak",
        "test-only guard stores the previous slot-peak watermark, and every u64 is a valid saved peak",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:OwnerId",
        "the test assigns each cache a sequence number and records its length",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:Reached",
        "test counters keep independent sets of starts and contexts",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:RequestWorkGuard",
        "the test guard holds no data",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work.rs:WorkKey",
        "each operation can record work for a recognizer",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests.rs:RecognitionResults",
        "the test records the result of each recognizer before it compares results",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests.rs:SegmentationCase",
        "the generator can join any four strings, including empty strings",
    ),
    (
        "crates/jbotci-morphology/src/segment/syllables.rs:Ends",
        "the caller can apply any cap to the shared list",
    ),
    (
        "crates/jbotci-morphology/src/segment/syllables.rs:StressQuery",
        "each validated point accepts either stress terminal",
    ),
    (
        "crates/jbotci-morphology/src/segment/syllables.rs:SyllableMemo",
        "the memo tables store independent recognizer results",
    ),
    (
        "crates/jbotci-morphology/src/segment/syllables.rs:SyllableQuery",
        "each validated point accepts any syllable kind",
    ),
    (
        "crates/jbotci-orthography/src/lib.rs:NormalizedLatinChar",
        "orthography conversion helper stores a normalized character plus stress flag",
    ),
    (
        "crates/jbotci-output/src/brackets.rs:BracketContext",
        "render context borrows source text and options without extra state rules",
    ),
    (
        "crates/jbotci-output/src/brackets.rs:GeneratedBracketFrame",
        "generated bracket rendering uses this as a mutable traversal stack frame; S-expression shape is normalized by sexpr::node and final rendering tests",
    ),
    (
        "crates/jbotci-output/src/brackets.rs:GeneratedBracketVisitor",
        "generated bracket rendering uses this as a mutable TreeVisitor accumulator; stack/root balance is controlled by TreeVisitor enter/exit calls and output tests",
    ),
    (
        "crates/jbotci-output/src/mekso/model.rs:PlainSpacing",
        "two flags of plain's separator state; every pair is a reachable state",
    ),
    (
        "crates/jbotci-output/src/mekso/model.rs:ChainLink",
        "every operator and operand pair is a valid link; the Chain invariant checks the operator levels",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:Children",
        "an iterator over the values that one node's children pushed, checked by each reduction as it takes them",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Recorder",
        "a test writer that records events; any recorded list is valid",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:TexWriter",
        "a sink for presentation events; its fence stack balances because the shared stream closes every node it opens",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:MathmlWriter",
        "a sink for presentation events that holds only its MathML element sink",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:CompactMathml",
        "an element sink that holds only its output",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:OpenMathml",
        "the builder invariant checks that the index names a step, and the Start step that the entry fills checks its width",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:MathmlOutlineBuilder",
        "the builder must stay mutable, so its impl invariant checks that each open element names a step; MathmlOutline checks the finished outline",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:LinearWriter",
        "a sink for presentation events that holds only its output",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:Frame",
        "a stack length and a cursor taken together before a walk; any pair is a valid start, and frame_words checks the span against the cursor after the walk",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:MeksoShape",
        "shape analysis accumulates independent operation and modifier flags",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:RecoveredProjection",
        "walker state changes on every event; visit states the bound of the next role record",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:RoleVisit",
        "an entry role and the first word of its node; every pair names a possible node",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:RoleRecord",
        "a pre-order record of one entry role; record fills the descendant count and the clean flag after the walk of its subtree",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:RecoveredRoles",
        "an accumulator of role records and a recovery item count; record keeps each record consistent with its subtree",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:Work",
        "test counters of token visits and leftover skip records; every count is a reachable state",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:Lcg",
        "the state of a test pseudo-random generator; every value is a valid state",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:SimpleLetterName",
        "walk counters for a MAhO operand; any count of letter strings with any flag is a reachable state, and of reads them together",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:LetterSeries",
        "the state of a letter string while it is read; letter and digit keep the shift rules, and finish refuses a pending shift",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:RecoveredLetterSumti",
        "one flag set by a walk over a recovered letter sumti; both values are valid",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:BrokenRow",
        "a test row of literal inputs and expectations; any strings are a valid row",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:AnaphorRow",
        "a test row of literal inputs and expectations; any strings are a valid row",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:ViewRow",
        "a test row of literal inputs and expectations; any strings are a valid row",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:AttachmentRow",
        "a test row of literal inputs and expectations; any strings are a valid row",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:Attachments",
        "a stack of base frames that changes on every base; enter, leave and owns state the frame bounds",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:InterleavingScan",
        "walk state of one scan: the base frames of the walk and one flag that only turns on; every combination is reachable",
    ),
    (
        "crates/jbotci-output/src/mekso/projection.rs:Projection",
        "walker state changes on every event; the methods that change it state the stack, mode and cursor rules",
    ),
    (
        "crates/jbotci-output/src/indentation.rs:InvalidIndentation",
        "The unit error marker carries no data and has no invalid state.",
    ),
    (
        "crates/jbotci-output/src/json.rs:JsonEntry",
        "JSON entry mirrors traversal metadata and may contain empty values",
    ),
    (
        "crates/jbotci-output/src/json.rs:MorphologyJsonBuilder",
        "builder validity is governed by traversal enter/exit sequencing",
    ),
    (
        "crates/jbotci-output/src/json.rs:MorphologyNodeInfo",
        "node info is derived from static morphology tree metadata",
    ),
    (
        "crates/jbotci-output/src/lib.rs:BracketRenderOptions",
        "render options are independent flags with no cross-field invariant",
    ),
    (
        "crates/jbotci-output/src/lib.rs:JsonRenderOptions",
        "The indentation type bounds the width. The rendering flags are independent.",
    ),
    (
        "crates/jbotci-output/src/lib.rs:TreeRenderOptions",
        "render options are independent flags with no cross-field invariant",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:DebugWriteCount",
        "The test counts writes and bytes as they arrive. A write can contain any number of bytes.",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:RecoveredBracketBuilder",
        "mutable visitor state is governed by enter and exit method contracts during traversal",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:RecoveredBracketFrame",
        "private mutable traversal frame accumulates children until pop while enter and exit methods govern its lifecycle",
    ),
    (
        "crates/jbotci-output/src/references.rs:GeneratedSyntaxWordCollector",
        "reference word collector holding render options and a growing word list, valid for every options/word combination; its ordering and numbering are audited by the jbotci-output reference prefix and duplicate-numbering tests",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceAnnotations",
        "annotation vectors are sorted/deduplicated projections from ReferenceDisplayModel",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceDisplayModel",
        "display model maps syntax ids to renderer annotations derived from semantic reference analysis",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceName",
        "reference name components are assembled by renderer naming logic and validated by focused tests",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceSource",
        "source metadata is an intermediate projection from syntax ids and rendered words",
    ),
    (
        "crates/jbotci-output/src/sexpr.rs:FlattenFrame",
        "private S-expression flatten traversal frame; stack sequencing controls pending and flattened child flow",
    ),
    (
        "crates/jbotci-output/src/trace.rs:TraceRenderOptions",
        "trace rendering now only carries a color flag, so all values are valid",
    ),
    (
        "crates/jbotci-output/src/tree.rs:CollapseFrame",
        "private tree-collapse traversal frame; stack sequencing controls pending and collapsed child flow",
    ),
    (
        "crates/jbotci-output/src/tree.rs:GeneratedReferenceDisplay",
        "public pairing of a reference analysis with the display model derived from it; that correspondence is not expressible as a cheap field predicate and the rendered arrows are audited by the jbotci-output tree reference-rendering tests",
    ),
    (
        "crates/jbotci-output/src/tree.rs:GeneratedSyntaxRenderModel",
        "stateless render-model marker type; all instances are equivalent",
    ),
    (
        "crates/jbotci-output/src/tree.rs:MorphologyTreeBuilder",
        "builder validity is governed by traversal enter/exit sequencing",
    ),
    (
        "crates/jbotci-output/src/tree.rs:RawGeneratedSyntaxRenderModel",
        "generated syntax render model is a zero-sized marker type with no state to validate",
    ),
    (
        "crates/jbotci-output/src/tree.rs:RecoveredSyntaxRenderModel",
        "recovered syntax render model is a zero-sized marker type with no state to validate",
    ),
    (
        "crates/jbotci-output/src/tree.rs:SyntaxTreeBuilder",
        "builder validity is governed by traversal enter/exit sequencing",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:FlatJsonBuilder",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:GeneratedJsonBuilder",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:JsonEntry",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:MorphologyJsonBuilder",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:MorphologyJsonSequenceBuilder",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:ProjectionChargeWriter",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:RecoveredJsonBuilder",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:WordLayerJsonBuilder",
        "builder state starts empty and gains handles through checked document methods",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:FailingSerialize",
        "the test serializer always returns its declared error and carries no state",
    ),
    (
        "crates/jbotci-output/src/json_deep_tests.rs:SyntaxShapeCounts",
        "the test counters are independent nonnegative counts from one syntax visit",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:RecoveredMorphologyItems",
        "the iterator borrows a segmentation whose error and region counts match at construction",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonDocument",
        "document nodes are built in postorder and every root or handle is checked on access",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonHandle",
        "each handle indexes the node appended by the same document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:ElidedSpec",
        "elision state derives spans and handles from the raw document and generated schemas",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:ElisionActions",
        "elision state derives spans and handles from the raw document and generated schemas",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:SpanSummary",
        "elision state derives spans and handles from the raw document and generated schemas",
    ),
    (
        "crates/jbotci-tree/src/pretty_debug.rs:CompactDebug",
        "the compact writer borrows a value that implements PrettyDebug",
    ),
    (
        "crates/jbotci-tree/src/pretty_debug.rs:IoCompactDebug",
        "the I/O adapter borrows a valid CompactDebug writer",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeEntry",
        "tree entry delegates label and value meaning to traversal metadata",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeNode",
        "tree node labels come from static traversal metadata",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeRenderer",
        "renderer owns options only",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeatures",
        "ALINE feature vectors are derived from a fixed IPA segment table",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineSimilarityScratch",
        "ALINE scratch rows are resized before scoring and arbitrary cached buffer contents are valid",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AttributedBoundary",
        "The boundary pairs a validated BoundaryFacts value with a borrowed validated SourceSpan without cross-field constraints.",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:IpaTokenizedText",
        "tokenized IPA text is assembled from tokenizer output and consumed as an internal paired return value",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:GlobPattern",
        "glob patterns are constructed only by compile_glob_pattern after token validation",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:VlackuCompositionPiece",
        "composition pieces are projected from validated morphology decomposition segments",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:VlackuSearchOutput",
        "lookup execution owns card, diagnostic, and worst-outcome aggregation semantics",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedBoundSumtiTailRef",
        "borrowed BO-tail view delegates validity to the invariant-bearing sourced tail it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedBridiTailBoJointRef",
        "borrowed BO-joint view delegates validity to the invariant-bearing sourced joint it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedBridiTailBoJointWithoutTailTermsRef",
        "borrowed BO-joint view delegates validity to the invariant-bearing sourced joint it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSelbriBridiTailRef",
        "borrowed selbri-tail view delegates validity to the invariant-bearing sourced or camxes-exp-prefixed tail it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSelbriBridiTailWithoutTailTermsRef",
        "borrowed selbri-tail view delegates validity to the invariant-bearing sourced or camxes-exp-prefixed tail it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedFaChainTermRef",
        "borrowed FA chain view delegates validity to the invariant-bearing guarded or unguarded FA chain term it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedTaggedTermRef",
        "borrowed tag-term view delegates validity to the invariant-bearing guarded or unguarded tag term it was built from",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:BridiNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:CeiAssignmentSource",
        "CEI assignment sources pair a closed CEI label with a syntax node id during validated traversal",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:DiscourseReferences",
        "reference facts are produced by the discourse traversal and exposed as an ordered edge slice",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFrame",
        "fixture frame records are stable projections of typed place frame facts",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureReferenceEdge",
        "fixture reference records are stable projections of typed discourse reference facts",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureSelbriPlace",
        "fixture relation-place records are stable projections of typed place assignments",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureSpanKey",
        "fixture span keys are derived from syntax source spans for expectation output only",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureSumtiAssignment",
        "fixture assignment records are stable projections of typed reference analysis facts",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:AssignmentPaths",
        "Joined assignments and conditional sites are independent sets of IDs in the same analysis.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FramePlace",
        "any place can be queried at any frame in the current analysis",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedBridiTailAnalysis",
        "bridi-tail analysis whose frame, term, and optional branch-cursor lists legitimately differ in length by connective shape; the resulting place assignments are audited by the jbotci-semantics reference tests and the semantics-refs fixture facet",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedDiscourseReferenceBuilder",
        "traversal-scoped discourse builder whose binding maps, mention lists, and quote/predicate stacks are legitimately unbalanced mid-walk; the edges it produces are audited by the jbotci-semantics quote, cei, goi, and prenex reference tests",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedIndexedSyntaxNode",
        "index entry pairing a generated node reference with metadata the builder makes correspond to it: enter_node sets id and preorder from the entry's own position in the node vector, parent and depth from the open node stack, and leaf_start from the running leaf cursor, exit_node closes leaf_end, and record_source_span widens the first and last source spans of every open ancestor; that correspondence is maintained by the builder's visit order rather than by a predicate over one entry, and it is audited by generated_syntax_index_records_root_and_ordered_spans and the semantics-refs fixture facet",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedPlaceAnalysisBuilder",
        "incremental place-analysis builder whose frame, assignment, and lookup maps are partial by construction while a walk is in progress; the finished analysis is audited by the jbotci-semantics place and conversion tests and the semantics-refs fixture facet",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedPrenexCeiAssignmentSourceCollector",
        "prenex cei collector holding an index borrow, a skip depth, and collected sources, every combination of which is reachable during traversal; its results are audited by the generated cei prenex and quote reference tests",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedPrenexRelationVariableBindingCollector",
        "prenex relation-variable collector holding an index borrow, a skip depth, and collected bindings, every combination of which is reachable during traversal; its results are audited by the generated prenex da scope and cei binding tests",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedReferenceAnalysis",
        "public aggregate of the syntax index, place analysis, and discourse references, whose mutual correspondence is not a cheap field predicate; it is audited by the jbotci-semantics projection tests and every semantics.refs fixture expectation",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedSyntaxIndex",
        "syntax index whose private node storage, reference lookup, and root id are built together in one constructor; the root and ordered-span consistency it relies on is audited by generated_syntax_index_records_root_and_ordered_spans and the semantics-refs fixture facet",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:GeneratedSyntaxIndexBuilder",
        "visitor accumulator whose open-node stack and leaf cursor are legitimately mid-flight during traversal; the index it produces is audited by the jbotci-semantics syntax index and projection tests",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:IntervalBridiTailJointRef",
        "borrowed view of one sentence-level interval joint: any tag with any bridi tail of a parsed interval connection is valid",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:NormalTermPlan",
        "Both arms can hold any sequence of steps. The walker saves the first at GIK.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:NodeMention",
        "node mention validity is maintained by discourse traversal and resolved through SyntaxIndex ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceAnalysis",
        "place-analysis map consistency is produced by PlaceAnalysisBuilder and exposed through typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:SavedRoutes",
        "A join can leave zero or more routes. Each destination can have a replacement or inherit an empty place.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceCursor",
        "place cursor is private traversal state initialized by constructors that choose the first numbered slot",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:RawSyntaxNodeId",
        "raw syntax node ids are opaque SyntaxIndex keys whose bounds are checked by node lookup",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceEdge",
        "reference edges are typed traversal facts whose id/index consistency is maintained by the builder",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceEdgeId",
        "reference edge ids are assigned by the builder and carried by ReferenceEdge facts",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceFixtureProjection",
        "fixture projection is a sorted serialization aggregate derived from ReferenceAnalysis",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:SelbriNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:SelbriPlaceFrameId",
        "place frame ids are opaque PlaceAnalysis keys whose bounds are checked by frame lookup",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:StatementNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:SumtiMention",
        "argument mention validity is maintained by discourse traversal and resolved through SyntaxIndex ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:SumtiNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:SumtiPlaceAssignmentId",
        "assignment ids are opaque PlaceAnalysis keys whose bounds are checked by assignment lookup",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:TanruUnitNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:TermNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:TextNodeId",
        "syntax node ids are opaque index keys whose validity is checked by SyntaxIndex typed lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:UseProjection",
        "NonZeroU8 ensures a positive rank. Only the place analysis can check the origin frame.",
    ),
    (
        "apps/jbotci/tests/excerpt_sweep.rs:SweepOutput",
        "The sweep compares every exit status and pair of output streams.",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:VlaseiOutcome",
        "The operation creates the analysis and its source together.",
    ),
    (
        "crates/jbotci-output/src/diagnostics/source_view.rs:CellBoundaries",
        "Cell cuts can fall between two different scalar boundaries.",
    ),
    (
        "crates/jbotci-output/src/diagnostics/source_view.rs:NormalizedBoundary",
        "The row gives each scalar boundary its meaning.",
    ),
    (
        "crates/jbotci-output/src/diagnostics/source_view.rs:TerminalWork",
        "The counters measure independent operations during a test.",
    ),
    (
        "crates/jbotci-output/src/diagnostics/source_view.rs:TerminalSource",
        "The projection builds its rows from the same indexed source.",
    ),
    (
        "crates/jbotci-source/src/window.rs:NormalizedScalarOffset",
        "A row checks the range of every scalar lookup.",
    ),
    (
        "crates/jbotci-source/src/window.rs:TerminalCellOffset",
        "A row checks the range of every cell lookup.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:IndexedSource",
        "The handle wraps a shared immutable document.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:IndexedDocument",
        "Private construction binds the lazy tables to the immutable text.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:Utf16Offset",
        "The source clamps every lookup to its UTF-16 length.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:ScalarOffset",
        "The source validates every lookup against its scalar count.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:ByteOffset",
        "The source validates every lookup against its byte length.",
    ),
    (
        "crates/jbotci-ide/src/line_index.rs:LineIndex",
        "The editor index wraps an owned indexed source.",
    ),
    (
        "crates/jbotci-source/src/lib.rs:SourceId",
        "source ids are opaque caller-provided labels",
    ),
    (
        "crates/jbotci-source/src/lib.rs:Spanned",
        "span and value each own their validity",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:AliasRule",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:ChainExpr",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:Condition",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumBranch",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumChoiceAlternative",
        "a generated enum arm pairs its emitted parser with its parsed dialect conditions, and every pair is valid",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumSplice",
        "any condition list and rule name form a splice entry; splice resolution rejects a rule name that is not an enum rule",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:GeneratedTreeModel",
        "syntax macro generated model state is assembled from typed grammar metadata",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:GrammarTypeEnv",
        "syntax macro generation environment is assembled from typed grammar metadata",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:NodeRule",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveredParserGeneration",
        "recovered parser generation state is built by fallible grammar analysis before code emission",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecursiveRule",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:StrictParserGeneration",
        "strict parser generation state is built by fallible grammar analysis before code emission",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:SyntaxGrammar",
        "syntax macro parser AST delegates validity to typed syn and grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/start_set.rs:Prover",
        "The scratch value holds the grammar, the memo, and the cycle stack. A name on the stack is unknown, so every combination of those fields is a valid scratch state.",
    ),
    (
        "crates/jbotci-syntax-macros/src/warnings.rs:WarningCatalog",
        "the declaration combines typed syntax fields and validated categories; parsing rejects duplicate names and codes before grammar analysis",
    ),
    (
        "crates/jbotci-syntax-macros/src/warnings.rs:WarningUses",
        "the visitor permits every combination of collected names and a parse error, including empty and partial traversal states",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_quantifier.rs:BaselineQuantifierRejection",
        "stateless parser rejection policy has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_relative.rs:BaselineReciprocalSoiRejection",
        "zero-sized whole-candidate classification policy has no independently invalid state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_relative.rs:BaselineRelativeContinuationRejection",
        "zero-sized whole-candidate classification policy has no independently invalid state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_relative.rs:ProhibitedRelativeConnectiveFreeModifierRejection",
        "zero-sized whole-candidate classification policy has no independently invalid state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:BaselineTagRejection",
        "stateless parser rejection policy has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:ClassifiedAtom",
        "the independent prefix flags and closed atom kind deliberately admit every typed combination",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:NonElidedNaheFihoTagTermRejection",
        "stateless parser rejection policy has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:PostNaExtensionTagRejection",
        "stateless parser rejection policy has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_termset.rs:BaselineGekSumtiRejection",
        "zero-sized whole-candidate classification policy has no independently invalid state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/description_leading.rs:ExpDescriptionLeadingSumtiRejection",
        "zero-sized whole-candidate classification policy has no independently invalid state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/description_leading.rs:ParsedTokenProbe",
        "a single accumulating flag whose every value is a valid state of the traversal",
    ),
    (
        "crates/jbotci-syntax/src/grammar/failure_tests.rs:Work",
        "The test collects counts and rule events independently. It compares them after each parse.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:RecoveredSourceExtentProbe",
        "one optional endpoint pair, so a half-set extent cannot be spelled at all",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:ChoiceCons",
        "a typed ordered-choice alternative list is valid for every head/rest parser pair",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:ChoiceNil",
        "the empty alternative list carries no data",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:SyntaxGrammarDialect",
        "generated grammar dialect flags are independent booleans projected from ParseOptions",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:SyntaxGrammarEnv",
        "generated grammar environment holds only the dialect snapshot",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectFeatureSet",
        "each declared feature has one boolean slot, and every combination is valid",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectFeatureCondition",
        "each known feature accepts either polarity, so every feature and negation pair is valid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:AttemptedParse",
        "test capture pairs a final recovered parse with a separate attempted-candidate sequence; rejected attempts need not occur in the final tree, and no cross-field equality is implied",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:BreadthWalker",
        "the closed three-state classification is the complete accumulator state; each value is valid and combine contracts enforce its transitions",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:FullPayloads",
        "test collector admits every sequence of borrowed typed Full nodes; its generated walker append contract controls collection order",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:LeafEvidence",
        "parsed-token presence and recovery uncertainty are independent flags: all four combinations are meaningful partial or complete traversal states",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:LegacyLinkPayloadRejection",
        "stateless rejection policy has exactly one valid value; candidate evidence is constrained by its strict and recovered classifier methods",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:LinkParents",
        "test collector admits every sequence of typed linkargs borrows, including empty and nested collections; association comes from the generated walker",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:NormalPayloads",
        "test collector admits every sequence of typed normal-term borrows; collection is append-only by its walker contract",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:ParsedTokens",
        "flat test accumulator admits every token-reference sequence; TreeVisitor atom events exclude recovery items without restricting valid token combinations",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:RecoveredTarget",
        "borrowed marker and payload fields deliberately admit all Valid and Error combinations; the generated walker selects their parent association",
    ),
    (
        "crates/jbotci-syntax/src/grammar/link_payload.rs:RecoveredTargets",
        "test collector admits every sequence of independently valid field-view pairs, with append ordering supplied by generated descent",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:ContextPathId",
        "a fixed-width interned path ID is valid only through its live payload arena, which the owning path values keep alive",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:ContextPathNode",
        "an optional preceding path ID, a constant-time innermost path ID, and a validated context form one interned path segment; interning checks both IDs",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:ContextPathSetId",
        "a fixed-width interned ordered path-set ID is valid only through its live payload arena",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:ContextPaths",
        "the exact path-set ID determines equality and hashing while the private owner keeps its arena alive",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:ExpectationGroups",
        "the exact ordered group-sequence ID determines equality and hashing while the private owner keeps its arena alive",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:GroupId",
        "a fixed-width interned terminal-group ID is valid only through its live payload arena",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:GroupSequenceId",
        "a fixed-width interned ordered group-sequence ID is valid only through its live payload arena",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:PayloadInterner",
        "private interning methods maintain exact-content maps, persistent vectors, and empty singleton IDs; live values own the arena",
    ),
    (
        "crates/jbotci-syntax/src/grammar/diagnostic_payload.rs:PayloadGeneration",
        "any interner in its cell is a valid generation, and the last payload that holds it drops it with every interned byte",
    ),
    (
        "crates/jbotci-process-table/src/lib.rs:BuildDepth",
        "the unit guard has exactly one value; it lowers the thread's build depth when it drops",
    ),
    (
        "crates/jbotci-process-table/src/lib.rs:ProcessTable",
        "an empty or built cell with any build function is a valid table, and the cell is set only by that function",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ChildRecoveryCheckpointObservations",
        "a valid observation range and shared validated observation node are independently valid child-frame data",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:DiagnosticCandidateCollection",
        "candidate merging appends local undo operations and swaps generations; private restore methods enforce marks, first order, and maximum extent",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:DiagnosticCandidateGeneration",
        "candidate merge methods maintain one furthest location, first-insertion order, and exact-content hash buckets",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:GeneratedModelNoopVisitor",
        "stateless generated-model validation visitor; all instances are equivalent",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ParserCheckpoint",
        "checkpoint mirrors parser-core save state with warning count, persistent warning history, and whether trace would record the save",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ParserState",
        "mutable parser inspector state uses impl invariants for parser-location and memo-key relationships",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ParserStateFinish",
        "parser finish value carries deduplicated warnings and optional trace report from ParserState",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ProbedFailureReport",
        "test report holding two rendered strings; any pair of strings is a valid report",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryAnchorIndex",
        "one failure start owns lazily built anchor tables whose pointer-and-length keys come from immutable grammar metadata",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointCollection",
        "mutable checkpoint arena state uses impl invariants for arena, identity, observation, replay-node, and deferred-root relationships",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointFrame",
        "the active frame's range and child observations refer to the separate checkpoint collection; snapshot construction checks their order against that collection",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointId",
        "checkpoint identities are private arena indices whose bounds are enforced by collection methods",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointIndex",
        "every private site-to-field threshold map is a valid existence-query index",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryFailureSearch",
        "one failure with its index and trial results; the recovery loop starts a new value for each failure, and the method contracts tie each directive to the index",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:CommittedRecoveryError",
        "the frames and the reported location come from one validated failure, and each list of frames is valid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/closing_words.rs:Stopped",
        "the marker has exactly one value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/closing_words.rs:ClosingWordSearch",
        "the search borrows validated inputs and fills its cells from them on first use",
    ),
    (
        "crates/jbotci-syntax/src/grammar/closing_words.rs:RecoveredWords",
        "empty and filled sets of word positions are valid, and the proof compares two of them",
    ),
    (
        "crates/jbotci-syntax/src/grammar/closing_words.rs:RecoveredWordsVisitor",
        "the walk state is private, and its walk keeps the open nodes and the words in step",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryFrameRank",
        "any rule frame with any rank and candidate order is a valid recovery frame rank",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryReachabilityKindTelemetry",
        "raw event counters deliberately admit every intermediate combination while telemetry is accumulated",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryReachabilityTelemetry",
        "local and boundary-resync telemetry are independent invariant-bearing counter snapshots",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryWorkState",
        "one active measurement scope owns independent counters and exact grammar-key sets indexed by rule instance and directive phase",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ReplayPendingItem",
        "a borrowed observation and its test-only provenance are independent; any pair is a valid queue item",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ReplayPendingMeta",
        "test-only replay provenance: any source identity with any index is a valid record",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SkippedTokens",
        "the test visitor collects any sequence of skipped tokens, including an empty sequence",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxDiagnosticCheckpoint",
        "candidate undo mark, observation cursors, and optional frame mark describe transaction snapshots; restoration checks compatibility with live state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxFrameRank",
        "any distance from an innermost frame and any candidate order form a valid frame rank",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxFrameRankWalk",
        "walk state: any position with any partial rank map and any cached extents is a valid point of the walk",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxMemoReplayEffects",
        "memo replay position and side effects are independently valid after typed output validation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxMemoRuleFrame",
        "rule frames intentionally represent every partial accumulation and finalization stage during parser descent",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:WarningHistory",
        "a persistent warning-list head and length are kept consistent by push and snapshot restore; drop preserves that relation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:WarningHistoryNode",
        "one validated warning and an optional persistent parent are valid history-node data",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxMemoSideEffects",
        "warning and diagnostic observation snapshots are independent replay payloads",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxMemoSuccessHit",
        "memo lookup returns a valid stored success plus its observed trial-sensitivity classification",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxMemoValue",
        "syntax memo values are type-erased parser outputs validated by typed downcast on lookup",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRecoveryMemoSession",
        "private trial allocation methods maintain monotonic identities and one active trial, promote full and recognition entries at finish, and drop local sensitive stores",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRecoveryMemoStore",
        "private memo APIs maintain exact memo keys and shared observation-node identities without target-by-node caches",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRecoveryMemoTrial",
        "a nonzero trial identity, shared view, local memo store, and session-unique observation-node allocator are independently valid components",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryTrialState",
        "the bundle is mutated in place on hot paths and bityzba wrappers have no DerefMut, so its relationships (consumption-stack length, consumed <= directives, abandoned-range order, construction-only target maps) are stated as impl invariants on ParserState",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryTrialMeasurementScope",
        "the scope restores the enclosing trial-measurement depth when it drops",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCatchUpMeasurementScope",
        "the scope restores the enclosing catch-up measurement depth when it drops",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryMemoProbeScope",
        "the guard saves both previous probe flags and restores them when it drops",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:SharedStack",
        "the optional persistent head, semantic length, and cached content hash form one stack; impl invariants and operations maintain their relationship",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:SharedStackIter",
        "the optional next node is a valid traversal state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:SyntaxParseError",
        "lifetime-bearing parser error preserves invariants through constructors and merge helpers",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:SyntaxParseErrorData",
        "copy-on-write parser error payload uses private construction and mutation paths over invariant-bearing fields",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Boxed",
        "type-erased parser storage is valid for every parser admitted by its constructor bounds",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Checkpoint",
        "cursor lifetime and inspector snapshot validity are enforced by their component types",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Cursor",
        "parse invocation identity is carried entirely by invariant lifetime markers",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Custom",
        "custom parser validity is fully expressed by the callback bound on its Parser implementation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:DropProbe",
        "unit test drop probe has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Empty",
        "unit parser has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:End",
        "unit parser has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Errors",
        "absence and presence of a routed alternative error are both valid driver states",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:IgnoreThen",
        "combinator validity is fully expressed by the parser bounds on its Parser implementation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:InputRef",
        "mutable parser invocation state is private and maintained by token and rewind operations",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Labelled",
        "parser, label, and context mode are independent until constrained by Parser implementation bounds",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:LocatedError",
        "every parser position and syntax error pair is a valid routed alternative",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Map",
        "combinator validity is fully expressed by parser and callback bounds on its Parser implementation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:MapExtra",
        "state access validity is enforced by the borrowed ParserState lifetime",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:MapWith",
        "combinator validity is fully expressed by parser and callback bounds on its Parser implementation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Or",
        "ordered alternatives need no relation beyond the shared output bound on their Parser implementation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:OwnedRecursiveRoot",
        "the root and family owner are coupled by private construction and each component owns its validity",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Recursive",
        "a weak recursive backedge may validly outlive its owner; parser execution checks owner availability",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RecursiveFamily",
        "shared family storage is always valid and node initialization is tracked by each OnceCell",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RecursiveFamilyStorage",
        "heterogeneous node arena accepts every parser node admitted by its erased trait bound",
    ),
    (
        "crates/jbotci-morphology/src/tree.rs:WordSource",
        "The current span can move when the caller remaps offsets. The original dialect span stays fixed.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/dialect_recovery_tests.rs:Case",
        "The regression tests compare the expected spans and locations for each case with the parser output.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/dialect_recovery_tests.rs:ParserOutcome",
        "The comparison records the tree, diagnostics, and selected directives from each test parse.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/dialect_recovery_tests.rs:RecoveryOrder",
        "The visitor updates the field stack as it walks the tree. The test compares the collected events in order.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/dialect_recovery_tests.rs:SelectedRecovery",
        "The recorder requires one effective failure location for each directive.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryRestrictedRegion",
        "The test identifies a restricted observation by its index and start within its source.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:DiagnosticStateSnapshot",
        "The test compares typed diagnostic state and canonical error IDs.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:ErrorSnapshot",
        "The test compares typed error content without cache warmth.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:FinalResultSnapshot",
        "The test compares the final tree, errors, and warnings.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:FrameSnapshot",
        "The test compares typed frame and observation data.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryDrain",
        "The test records the triggering and drained original ordinals in order.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEnd",
        "The test records the result and final state of one full parser attempt.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryProposal",
        "The test records a proposed directive chain, its grade, and its classification.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryRunScope",
        "The guard clears the thread-local recorder on finish or unwind.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistorySchedule",
        "The test compares proposals, drains, the selected success, and the typed result.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryState",
        "The recorder owns scoped ordinal, writer, and snapshot state.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryStream",
        "The test compares exact events, ends, memo finishes, schedule, and error arena.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryWriter",
        "The test identifies an insertion by original attempt, rule, start, outcome, and occurrence.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/location.rs:ProbeSuccess",
        "The probe captures its token endpoint before rewind. The endpoint tracks progress independently of the span and parsed value.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/location.rs:TokenLocation",
        "The constructors bound the index by the token count of its stream.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoverySyntaxMemoInProgressKey",
        "The rule instance and directive index identify the in-progress memo entry. The parser supplies them at lookup.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoverySyntaxMemoKey",
        "The trial ID and directive index select a partition for the typed rule instance.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRuleFrame",
        "The rule instance owns the rule name and start. The recovery flag is independent.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RecursiveNode",
        "both declared and defined OnceCell states are valid phases of recursive grammar construction",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:SimpleSpan",
        "all endpoint pairs are valid because compatibility requires inverted empty spans between tokens",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Spanned",
        "the generic value and span components each own their validity without a cross-field constraint",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:Then",
        "combinator validity is fully expressed by the parser bounds on its Parser implementation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/peho_forethought.rs:CamxesArrayRejection",
        "the rule has no state and has one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/peho_forethought.rs:PehoLessForethoughtRejection",
        "stateless parser rejection policy has exactly one valid value",
    ),
    (
        "crates/jbotci-syntax/src/grammar/peho_forethought.rs:ReferenceMexFinder",
        "the two flags track independent findings, so every combination is valid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/sumti_operand_tier.rs:QuantifierBearingSumtiRejection",
        "zero-sized whole-candidate classification policy has no independently invalid state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/tokens.rs:IncompleteKindCandidate",
        "diagnostic incomplete-kind candidates are copied ranking tuples built only from syntax metadata",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:ContinuationTestClock",
        "test clock stores the previous elapsed value so Drop can restore it; every duration is valid",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:GeneratedModelSourceSpanVisitor",
        "generated source-span visitor validity is enforced by Rust references and lifetimes",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:ParseOptions",
        "parse options are independent caller-selected controls",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:RecoveredSyntaxErrorIndexVisitor",
        "recovered syntax error-index visitor carries independent traversal state and error count",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:RecoveredSyntaxParseAttempt",
        "recovered parse attempt combines parser result with optional trace report without extra cross-field constraints",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:RecoveredTokenAndErrorVisitor",
        "test visitor is mutable traversal accumulator state checked by the enclosing recovery assertions",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxConstructMetadata",
        "syntax construct metadata is a static parser table consumed by trace formatting",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxParseAttempt",
        "parse attempt combines parser result with optional trace report without extra cross-field constraints",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxRecoveryErrorPolicy",
        "both limits are nonzero by type and independently configurable; an explicit global hard-cap override may be smaller than the locality limit",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxRecoveryParseAttempt",
        "recovery parse attempt combines a validated strict-or-recovered outcome with an independent optional trace report",
    ),
    (
        "crates/jbotci-syntax/src/tree.rs:TokenSourceAttributionOrder",
        "The visitor adds syntax tokens to the validated source attribution state.",
    ),
    (
        "crates/jbotci-syntax/src/tree.rs:TokenIdentity",
        "private Arc-backed cache key is constructed only from validated Token and intentionally defines identity by allocation address",
    ),
    (
        "crates/jbotci-syntax/src/tree.rs:WithFreeModifiers",
        "generic wrapper delegates validity to its payload and FreeModifierSyntax",
    ),
    (
        "crates/jbotci-tree-macros/src/lib.rs:TreeChildFlags",
        "tree macro child flags are independent switches parsed from field attributes",
    ),
    (
        "crates/jbotci-tree-macros/src/lib.rs:TreeModelOptions",
        "tree macro options are independent switches parsed from macro attributes",
    ),
    (
        "crates/jbotci-tree-macros/src/view.rs:ProjectedField",
        "syntax fragments hold the projected type and both source expressions. The compiler constrains the generated code",
    ),
    (
        "crates/jbotci-tree/src/pretty_debug.rs:IndentLeaf",
        "A leaf borrows the writer prefix. Its line position can change independently.",
    ),
    (
        "crates/jbotci-tree/src/pretty_debug.rs:IoDebug",
        "The adapter borrows one raw debug value. It has no other state.",
    ),
    (
        "crates/jbotci-tree/src/pretty_debug.rs:PrettyDebugWriter",
        "The writer mutates its fields in place. The impl contracts enforce the indentation rule.",
    ),
    (
        "crates/jbotci-tree/src/pretty_debug.rs:RawDebug",
        "The wrapper borrows a value. The value type defines all constraints.",
    ),
    (
        "crates/jbotci-tree/src/view.rs:ChainView",
        "the generic head and link types constrain their values. The view adds no constraint between them",
    ),
    (
        "crates/jbotci-tree/src/view.rs:StrictSource",
        "the unit marker has no data. Its implementation fixes strict validity at compile time",
    ),
    (
        "crates/jbotci-tree/src/view.rs:RecoveredSource",
        "the unit marker has no data. Its implementation selects recovered evidence at compile time",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_relative.rs:RecoveredModifierProjection",
        "the test projection marker has no data. Its trait implementation fixes both element conversions",
    ),
    (
        "crates/jbotci-tree/src/view.rs:FieldView",
        "borrowed prefix slice and projected payload are independent components constrained by their element and view types",
    ),
    (
        "crates/jbotci-tree/src/view.rs:WithFreeModifiersView",
        "the generic value and modifier types constrain their values. The view adds no constraint between them",
    ),
    (
        "crates/jbotci-tree/tests/pretty_debug.rs:struct",
        "The fixture exercises raw identifiers on an ordinary struct. Any field value is valid.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:AtomCount",
        "The walker counts any number of atoms that the tree visits.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:DebugOnlyValue",
        "Every usize is valid for the atom that must not acquire a Serialize impl.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:ForeignDerive",
        "The newtype can hold any instance of the test atom.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:ForeignRead",
        "The recovery fixture can hold any instance of the test atom.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:Leaf",
        "The leaf can hold any instance of the test atom.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:LeafValue",
        "Every usize is a valid value for this test atom.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:Names",
        "The visitor records any sequence of names that the tree emits.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:Nodes",
        "The visitor records any sequence of constructor names that the tree emits.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:type",
        "The root can hold any instance of the test enum.",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:CountingAllocator",
        "the test allocator has no fields or state",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:DefaultForwardingVisitor",
        "the test visitor accumulates rendered event tags in order",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:FlatOrderVisitor",
        "the test visitor accumulates rendered leaves, absent optional fields, and error origin tags",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:QuoteBody",
        "synthetic quote body test fixture exercises arbitrary sequence, tuple, and shared child combinations",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:RecursiveOrderWalker",
        "the test walker accumulates rendered leaf and error tags in traversal order",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:TermNode",
        "synthetic term test fixture delegates non-empty spelling validity to Word",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:TextQuote",
        "synthetic quote test fixture delegates component validity to Word, FreeModifierSyntax, and QuoteBody",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:UnnamedNewtype",
        "synthetic unnamed newtype test fixture delegates non-empty spelling validity to Word",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:WithFreeModifiers",
        "synthetic strict free-modifier wrapper delegates validity to its generic payload and modifier types",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:ZeroAllocViewCounter",
        "the test counter accepts every usize count and walker contracts constrain each increment",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:ZiBeforeZi",
        "synthetic newtype product test fixture delegates marker and modifier validity to WithFreeModifiers<Word>",
    ),
    (
        "crates/jbotci-tree/tests/syntax_view.rs:Child",
        "the test child accepts every string",
    ),
    (
        "crates/jbotci-tree/tests/syntax_view.rs:Counter",
        "both counters accept every usize value. Walker contracts constrain each update",
    ),
    (
        "crates/jbotci-tree/tests/syntax_view.rs:CountingAllocator",
        "the allocator has no fields or state",
    ),
    (
        "crates/jbotci-tree/tests/syntax_view.rs:Root",
        "the test root accepts every child sequence and optional child",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:Chain",
        "structural head/links pair generic over both components, so every combination is valid by construction; chain traversal is audited by the jbotci-tree walker tests and the chain-link split tests in the Gentufa and output renderers",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:LeafNode",
        "tree macro test fixture intentionally has no extra field invariant",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:MissingRecoveryMarker",
        "projection keys accept every source position and diagnostic index",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:NodeKindVisitor",
        "tree macro test visitor stores collected labels",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:NodeTrailing",
        "optional boxed Vec1<RecoveryError<E>> enforces non-emptiness whenever heap storage is allocated",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:PairNode",
        "tree macro test fixture intentionally has no extra field invariant",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:PrefixedField",
        "non-empty prefix invariant is enforced by Vec1<RecoveryError<E>>, and payload validity is owned by T",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:ProjectionRecoveryItem",
        "projection test probes intentionally exercise independent recovery kind, index, and span combinations",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecordingVisitor",
        "tree macro test visitor stores traversal events",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecoveredRecordingVisitor",
        "tree macro recovered test visitor stores traversal events",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:BreakAtEvent",
        "The test records each event kind and stops at the selected one.",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecoveryConversionError",
        "first recovery error encountered in walk order pairs a validated TreePath with a typed recovery item",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecoveryError",
        "shared AST error node wraps one typed recovery item whose own type owns all constraints",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecoveryProjection",
        "projection state is either empty or stores one validated marker key",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:SkippingVisitor",
        "tree macro test visitor stores a skip filter and collected traversal events",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:TreePath",
        "tree paths are any ordered sequence of validated path steps; tree-relative validity is checked during lookup",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ForwardedSeqDeserializer",
        "streaming sequence deserializer adapter wraps an arbitrary SeqAccess cursor",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ForwardedStrDeserializer",
        "streaming borrowed string deserializer adapter forwards any str slice",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ForwardedStringDeserializer",
        "streaming owned string deserializer adapter forwards any String buffer",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:NullDeserializer",
        "stateless unit/none deserializer adapter carries only a phantom error marker",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:PreloadedKeyMapAccess",
        "streaming MapAccess adapter buffers at most one already-read key ahead of the remaining map cursor",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:PreloadedMapDeserializer",
        "streaming map deserializer adapter pairs an optional buffered first key with the remaining map cursor",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:RecoveredFieldVisitor",
        "stateless Serde visitor carries only phantom payload and error type parameters",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:RecoveredVisitor",
        "stateless Serde visitor carries only phantom payload and error type parameters",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:RecoveryErrorRef",
        "borrowed serializer adapter wraps one reference to E without cloning",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarDeserializer",
        "single-scalar deserializer adapter forwards any already-visited Serde scalar value",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:WithFreeModifiersVisitor",
        "stateless Serde visitor carries only phantom value and modifier type parameters",
    ),
    (
        "crates/jbotci-ui/src/browser_dom.rs:BrowserWait",
        "One browser registration pairs its ID with its callback. The pending flag changes on delivery.",
    ),
    (
        "crates/jbotci-ui/src/browser_dom.rs:ListenerRegistration",
        "The listener guard enforces the name. This record removes its registered callback on drop.",
    ),
    (
        "crates/jbotci-ui/src/browser_history.rs:ScrollPosition",
        "Browser history supplies a numeric pair. Each coordinate is independent.",
    ),
    (
        "crates/jbotci-ui/src/browser_lifecycle_harness.rs:SchedulerProbe",
        "The test target and counter can exist before the first request or mounted signal.",
    ),
    (
        "crates/jbotci-ui/src/desktop_dom.rs:DesktopBridgeConnection",
        "The bridge enforces the name. The connection owns the eval and its reader until it ends.",
    ),
    (
        "crates/jbotci-ui/src/desktop_dom.rs:DesktopShellMount",
        "The shell context stores the mount number that it received.",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:ReferenceOverlayClaim",
        "The guard clears its mount's claim flag on drop.",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:ShellDomHandlers",
        "The array always holds nine registered listeners.",
    ),
    (
        "crates/jbotci-ui/src/routing.rs:RouteTimers",
        "Each slot independently holds zero or one task.",
    ),
    (
        "crates/jbotci-ui/src/cukta.rs:CuktaPageSnapshot",
        "cukta page snapshots group memoized render inputs whose validity is enforced by source state and clamped width helpers",
    ),
    (
        "crates/jbotci-ui/src/diagnostics.rs:DiagnosticOverlayMark",
        "diagnostic overlay marks are transient render annotations whose index is validated against the paired diagnostics slice at render time",
    ),
    (
        "crates/jbotci-ui/src/diagnostics.rs:TextareaOffset",
        "The conversion bounds the position using the source text and its CRLF pairs.",
    ),
    (
        "crates/jbotci-ui/src/f2llm_webgpu_runtime.rs:JbotciF2LlmTokenizer",
        "F2LLM tokenizer facade wraps tokenizer state already validated during artifact loading",
    ),
    (
        "crates/jbotci-ui/src/f2llm_webgpu_runtime.rs:JbotciF2LlmWebGpuRuntime",
        "F2LLM WebGPU runtime facade wraps runtime state already validated during artifact loading",
    ),
    (
        "crates/jbotci-ui/src/f2llm_webgpu_runtime.rs:JsProgressSink",
        "JavaScript progress callbacks are optional opaque host functions; their behavior is checked when awaited",
    ),
    (
        "crates/jbotci-ui/src/f2llm_webgpu_runtime.rs:JsVectorStore",
        "JavaScript vector-store callbacks are opaque host functions whose failures are typed at the async boundary",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:MeasuredReferenceMarker",
        "The rect has its own invariant, and a marker with any key can be anywhere on the page.",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:LabelCardsText",
        "A test page can show any text.",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:DesktopReferenceMarkerMetrics",
        "desktop reference marker metrics are direct layout measurements used by overlay placement",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:DesktopReferenceOverlayMetrics",
        "desktop reference overlay metrics are direct layout measurements used by overlay placement",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:GentufaPageSnapshot",
        "gentufa page snapshots group memoized diagnostic render inputs whose source state owns validity",
    ),
    (
        "crates/jbotci-ui/src/load_more.rs:ListOwner",
        "The shell supplies Dioxus handles. The live key and the request constrain their values at the transition.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:GimfihiTestSlot",
        "the gimfihi test slot groups the two shell-owned gimfihi signals a DOM test reads back; either may still be unset before the app mounts",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:AppTestDom",
        "the app DOM test harness groups a VirtualDom with root-context slots whose contents the shell owns; no field combination is invalid",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:BlockReferenceFitMetrics",
        "block reference fit metrics are measured renderer geometry consumed by fitting effects",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:BlockReferenceFitUpdate",
        "block reference fit updates are transient DOM measurement results applied immediately",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:BlockReferenceHeightLayoutMetrics",
        "block reference height layout metrics are measured renderer geometry consumed by sizing effects",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:BlockReferenceHeightMetrics",
        "block reference height metrics are measured renderer geometry consumed by sizing effects",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:BlockReferenceHeightUpdates",
        "block reference height updates are transient DOM measurement results applied immediately",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:CuktaEditionFitClaim",
        "a measurement's claim on the verdict, meaningful only as an identity; the unit it wraps carries no state to constrain",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:CuktaEditionFitMetrics",
        "cukta edition fit metrics are the two raw widths a desktop webview measurement reports, checked by the caller before they decide anything",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:CuktaEditionLayoutKey",
        "names which sidebar rules size the edition row; overlay or not and shown or not are independent, so every combination is a layout that exists",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:CuktaEditionReleaseFitState",
        "pairs the verdict the renderer reads with the token deciding which measurement may write it; the two signals are independent handles and neither constrains the other",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:DesktopGentufaTreeAnchorMetrics",
        "desktop tree anchor metrics are direct layout measurements used to derive overlay geometry",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:DesktopGentufaTreeLayout",
        "desktop tree layout is a transient overlay geometry result derived from measured rows",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:ElementResizeObserver",
        "owns a browser resize observer and the closure it calls; the pairing is the whole point and neither half constrains the other",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:VlackuFiltersDismissal",
        "owns the document listeners (or, on the desktop webview, the script and the task that watches it) that dismiss the open dropdown; the pairing is the whole point, and dropping the value removes them",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:DesktopGentufaTreeMetrics",
        "desktop tree metrics are direct layout measurements used to derive overlay geometry",
    ),
    (
        "crates/jbotci-ui/src/reference_tooltip.rs:ActiveReferenceTooltip",
        "the active card pairs independent validated content, marker identity, route prefix and interaction mode",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:DesktopTooltipMeasure",
        "desktop tooltip measurement is direct platform geometry consumed by placement code",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:DesktopTooltipPlacement",
        "desktop tooltip placement is derived transient UI geometry used immediately for rendering",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:GentufaTreeLineAnchor",
        "tree line anchors are derived from rendered row positions and are validated by layout tests",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:JvozbaPaneMetrics",
        "jvozba pane metrics are direct layout measurements used to derive pane placement",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:NativeEmbeddingSearchWorkerHandle",
        "native embedding worker handle owns channels whose lifecycle is managed by setup and shutdown code",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:ReferenceBottoms",
        "reference bottoms are transient browser DOM measurements checked by reference height sizer tests",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncActivityGuard",
        "activity guard is an RAII token whose cleanup invariant is enforced by finish and Drop",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncActivityTask",
        "activity tasks are internal guard tokens created only by AsyncActivityState::begin",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:CuktaAsyncPageState",
        "async page state is transient UI cache data keyed and replaced by latest-wins worker tasks",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:CuktaSemanticResultState",
        "cukta semantic result state mirrors browser worker hits and is keyed by the committed search state",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:CuktaTocInteractionState",
        "cukta TOC interaction state is transient UI state normalized by event handlers",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:DialectHighlightToken",
        "dialect highlight tokens are transient lexer spans consumed only by the browser highlighter",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:EmbeddingModelOption",
        "embedding model options are fixed presentation rows projected from the embedding model catalog",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:EmbeddingSettingsState",
        "embedding settings state is transient browser worker status parsed from JSON responses",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:GentufaAsyncPageState",
        "async page state is transient UI cache data keyed and replaced by latest-wins worker tasks",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:GentufaComputeInputs",
        "gentufa compute inputs are a Dioxus reactive dependency bundle constrained by field types and downstream request construction",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:GentufaDisplayState",
        "gentufa display toggles are three independent boolean URL controls with no invalid combination",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:GentufaLayoutInputs",
        "gentufa layout inputs are a Dioxus reactive dependency bundle of render state and measured lengths",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:GimfihiAsyncResultState",
        "async result state is transient UI cache data keyed and replaced by latest-wins worker tasks",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:HoveredReference",
        "The key comes from a rendered reference marker, and any key can be under the pointer.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:LatestAsyncTask",
        "latest-task state couples Dioxus task handles with activity ids returned by the activity state",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:UserSettings",
        "browser settings are persisted transport state constrained by closed enum fields",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:VlackuAsyncResultState",
        "async result state is transient UI cache data keyed and replaced by latest-wins worker tasks",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:VlackuJvozbaDragState",
        "vlacku jvozba drag state is transient browser pointer state constrained by drag handlers",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:VlackuJvozbaPaneState",
        "vlacku jvozba pane state is transient persisted UI state normalized by load/save helpers",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:VlackuSemanticResultState",
        "vlacku semantic result state mirrors browser worker hits and is keyed by the committed search state",
    ),
    (
        "crates/jbotci-ui/src/pane_scroll.rs:BookFontWait",
        "the task slot holds a handle until the effect or unmount cancels it; the handle may already have finished, and the availability signal records the last wait result independently",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindWork",
        "test-only work counters; every count is a valid count",
    ),
    (
        "crates/jbotci-ui/src/page_find_view_tests.rs:FindHostSignals",
        "the struct only bundles the signals of a test find host",
    ),
    (
        "crates/jbotci-ui/src/shell.rs:RoutePageSignals",
        "the struct only bundles the signals that the route pages read",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindPresentation",
        "the fields are private to the inline module, and its constructors build the paint index from the stored view",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:DrawnPageFind",
        "the view memo can change after the render that drew the presentation, so no relation between the fields holds for the life of a value",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindState",
        "page-find state is a transient UI aggregate whose per-route fields are validated by PageFindRouteState",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindLeafId",
        "every position is a valid leaf ID; the frozen view checks that its IDs are dense",
    ),
    (
        "crates/jbotci-ui/src/cukta.rs:CllViewContext",
        "every site, signal, base path and orthography is a valid context for a CLL view",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:GentufaResultSignals",
        "the struct only bundles the signals that the gentufa result view writes",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:GentufaResultValues",
        "every combination of the current gentufa values is a valid page state",
    ),
    (
        "crates/jbotci-ui/src/gentufa.rs:GentufaResultSerial",
        "a result serial is an opaque counter value, and every u64 names a result",
    ),
    (
        "crates/jbotci-ui/src/vlacku.rs:VlackuCardSignals",
        "the struct only bundles the signals that the vlacku card actions write",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:EmbeddingSearchRequest",
        "embedding search requests are platform DTOs checked by service preconditions before execution",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:EmbeddingSearchResponse",
        "embedding search responses are platform DTOs produced from validated search hits",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:EmbeddingSetupProgress",
        "embedding setup progress is a platform transport projection of SetupProgress",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:EmbeddingStatus",
        "embedding status is platform transport state produced by embedding setup and search services",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:ExportRequest",
        "export requests combine renderer payloads and dimensions already validated by export callers",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:JvozbaPaneLayout",
        "platform jvozba pane layout is a transient placement result derived from measured viewport state",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:MemorySettingsStore",
        "memory settings store is fallback platform state constrained by typed settings values",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:NativeComputeService",
        "native compute service is a zero-sized desktop service facade",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:PlatformServiceError",
        "platform service errors carry display diagnostics produced by service implementations",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:Rect",
        "platform rectangles are direct geometry DTOs supplied by browser or desktop layout measurements",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:Size",
        "platform size is a direct geometry DTO supplied by browser or desktop layout measurements",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:TooltipPlacement",
        "platform tooltip placement is transient geometry produced by platform layout services",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:UnsupportedClipboardService",
        "unsupported clipboard service is a zero-sized platform fallback",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:UnsupportedEmbeddingService",
        "unsupported embedding service is a zero-sized platform fallback",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:UnsupportedExportService",
        "unsupported export service is a zero-sized platform fallback",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:Viewport",
        "platform viewport is a direct geometry DTO supplied by browser or desktop layout measurements",
    ),
    (
        "crates/jbotci-ui/src/routing.rs:PendingLocalRouteWrites",
        "pending route writes are transient browser navigation synchronization state normalized by record and consume helpers",
    ),
    (
        "crates/jbotci-ui/src/routing.rs:RouteLocationSyncAction",
        "route sync action pairs parsed route state with a hydration flag derived by browser navigation handlers",
    ),
    (
        "crates/jbotci-ui/src/tests.rs:VlackuControlsFixture",
        "test fixture naming the layout, the dropdown flag and the dictionary state that a rendering test starts from; the tests choose every combination on purpose",
    ),
    (
        "crates/jbotci-ui/src/tests.rs:VlackuHistoryTestRoute",
        "test route wraps one validated JbotciRoute and changes only the page that the test renders",
    ),
    (
        "crates/jbotci-ui/src/vlacku.rs:TooltipHeadwordTrigger",
        "both values of the private flag are valid. for_link and not_link_to_headword are the only constructors, and for_link sets the flag from the trigger target",
    ),
    (
        "crates/jbotci-ui/src/vlacku.rs:VlackuControlsState",
        "the shell's two independent handles for the filter controls: the measured layout and the dropdown flag; no value of one constrains the other, and the flag is cleared by the transition out of the compact layout rather than held as an invariant",
    ),
    (
        "crates/jbotci-ui/src/vlacku.rs:VlackuDraftState",
        "draft stores independent text inputs and shared search choices. Every field combination is valid, including empty inputs and unnormalized URL values",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaModeOption",
        "web Cukta mode options are fixed UI selector DTOs built by cukta_mode_options",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaSectionLink",
        "web Cukta section links are presentation DTOs built from resolved CLL sections",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaSemanticSearchHit",
        "web semantic hit DTOs are parsed from browser worker vector-search output before rendering",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaTargetOption",
        "web Cukta target options are fixed checkbox DTOs built from normalized target state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaTocNode",
        "web Cukta TOC nodes are presentation DTOs built from the parsed CLL chapter tree",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebSearchState",
        "web Cukta search state is normalized by normalize_cukta_state before page building",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebState",
        "web Cukta route state is normalized by parse_cukta_web_route and normalize_cukta_state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaBlocksProjectionOptions",
        "projection options pair already validated block options with an independent compound toggle",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaCell",
        "web cells are renderer transport data built from parser leaves",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaError",
        "web error payload preserves structured parser diagnostics for transport",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaMeksoPresentation",
        "mekso presentation is assembled from the shared projection and checked by host tests",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaSuccess",
        "successful gentufa response is assembled by parse_gentufa_indexed_for_web and checked by focused tests",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaTreeGuide",
        "gentufa tree guide geometry is derived from rendered syntax rows and covered by web-core tests",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaTreeRow",
        "tree rows are renderer transport data built from syntax traversal order",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebExport",
        "web export is renderer transport data assembled only after SVG or PNG export succeeds",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebExportRequest",
        "web export request combines validated route state with a closed orthography selector",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebOptions",
        "web options are independent presentation controls with serde defaults",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebRequest",
        "web request is a serde transport envelope validated by the parser entry point",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebState",
        "gentufa route state is normalized by parse and canonical URL builders before use",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GimfihiPresetOption",
        "gimfihi preset options are fixed UI selector rows built from the preset table",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GimfihiWebResult",
        "gimfihi result payload is assembled from the shared composer and covered by web-core tests",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GimfihiWebSource",
        "gimfihi web source rows are editable URL/UI state normalized before request construction",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GimfihiWebState",
        "gimfihi web state is a direct URL/local UI state envelope normalized by the result builder",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuCompositionPiece",
        "composition pieces are display projections from morphology/jvozba decomposition output",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuDictionaryCountNode",
        "dictionary count tree nodes are derived summary data from embedded dictionary metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuDictionaryInfo",
        "dictionary info is derived summary data from the embedded dictionary",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaItem",
        "web jvozba items are persisted UI input state validated by the shared jvozba builder",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaSegment",
        "web jvozba segments are display projections from shared jvozba builder output",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuSemanticSearchHit",
        "web semantic hit DTOs are parsed from browser worker vector-search output before rendering",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWebState",
        "vlacku web state is a direct URL/local UI state envelope normalized by the result builder",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWordTypeOption",
        "word type filter options are derived from embedded dictionary metadata each render",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebFeatureAvailability",
        "feature flags are fixed transport data for currently enabled web functionality",
    ),
    (
        "tests/fixture_suite.rs:FakeBackend",
        "fixture test backend stores scripted outputs and captured invocations",
    ),
    (
        "tests/fixture_suite.rs:RecoveredSyntaxTreeExpectationVisitor",
        "fixture test visitor is transient mutable accumulator state converted into validated recovered tree expectations",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:CllSelector",
        "fixture selector validity is checked by fixture profile loading",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:CommandOutputExpectation",
        "fixture expectation payload is checked by fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:DiagnosticExpectation",
        "fixture diagnostic payload is validated by exact runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:Expectations",
        "fixture expectation aggregate permits absent facets",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureExport",
        "fixture export is a serialization aggregate",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureLojbanSourceShape",
        "fixture source shape records raw TOML key presence so invalid combinations can be diagnosed",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureSummary",
        "fixture summary is derived reporting data",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:GentufaOutputExpectation",
        "fixture expectation aggregate permits absent gentufa output formats",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:ImportSummary",
        "fixture import summary is derived reporting data",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaExpectation",
        "jvozba fixture expectations are checked by exact fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaOutputExpectation",
        "jvozba output fixture expectations are checked by exact fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaSegmentExpectation",
        "jvozba segment fixture expectations are checked by exact fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:LoadedTestCase",
        "loaded fixture combines a test case with its source path",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:MorphologyExpectation",
        "fixture expectation payload is checked by fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:MuplisSelector",
        "fixture selector validity is checked by fixture profile loading",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:OutputExpectations",
        "fixture expectation aggregate permits absent output formats",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:ReferenceExpectation",
        "semantic refs expectation payload is checked by fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:OrthographyBracketExpectations",
        "fixture expectation aggregate permits absent orthography-specific outputs",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:SemanticsExpectations",
        "fixture expectation aggregate permits absent semantic facets",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:SyntaxExpectation",
        "fixture expectation payload is checked by fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:TestCase",
        "fixture loading validates ids, facets, and expectation shape",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:TestCaseWire",
        "fixture wire shape preserves raw optional source fields before loader-level validation",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:TextExpectation",
        "fixture expectation payload is checked by fixture runner comparisons",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:TextExpectationTable",
        "fixture text expectation wire table is validated immediately after deserialization",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:VlaseiOutputExpectation",
        "fixture expectation aggregate permits absent vlasei output formats",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:XfailExpectation",
        "fixture xfail reason validation is handled by fixture loading",
    ),
    (
        "xtask-common/src/fixtures/runner.rs:FacetResult",
        "runner result combines facet status with diagnostic messages",
    ),
    (
        "xtask-common/src/fixtures/runner.rs:RunSummary",
        "runner summary is derived reporting data",
    ),
    (
        "xtask/src/main.rs:Cli",
        "xtask CLI root delegates input validation to clap",
    ),
    (
        "xtask/src/main.rs:DistServerArgs",
        "xtask dist-server args delegate validation to clap defaults and command code",
    ),
    (
        "xtask/src/main.rs:RenderDockerBuildArgs",
        "xtask render Docker build args delegate validation to clap defaults and command code",
    ),
    (
        "xtask/src/main.rs:RenderDockerRunArgs",
        "xtask render Docker run args delegate validation to clap defaults and command code",
    ),
    (
        "xtask/src/main.rs:ServeWebReleaseArgs",
        "xtask release web server args delegate validation to clap defaults and command code",
    ),
    (
        "crates/bityzba/tests/contract_scanner/qualified/src/lib.rs:QualifiedType",
        "The contract scanner fixture accepts any field value.",
    ),
    (
        "crates/jbotci-syntax-macros/tests/syntax_grammar.rs:ExternalSyntax",
        "The test node contains one fixture token.",
    ),
    (
        "crates/jbotci-syntax-macros/tests/syntax_grammar.rs:ItemSyntax",
        "The test node contains one fixture token.",
    ),
    (
        "crates/jbotci-syntax-macros/tests/syntax_grammar.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/tests/syntax_grammar.rs:WithFreeModifiers",
        "The test type accepts any test value and sequence of modifiers.",
    ),
    (
        "crates/jbotci-syntax-macros/tests/syntax_grammar.rs:gen",
        "The raw identifier fixture stores any usize.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/colliding_rule_syntax_types.rs:SyntaxGrammarEnv",
        "The grammar compile-fail fixture needs a stateless environment type.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/colliding_rule_syntax_types.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/missing_argument_comma.rs:SyntaxGrammarEnv",
        "The grammar compile-fail fixture needs a stateless environment type.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/missing_argument_comma.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/splice_of_struct_rule.rs:SyntaxGrammarEnv",
        "The grammar compile-fail fixture needs a stateless environment type.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/splice_of_struct_rule.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/splice_variant_collision.rs:SyntaxGrammarEnv",
        "The grammar compile-fail fixture needs a stateless environment type.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/splice_variant_collision.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/undocumented_generated_model.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/unknown_enum_branch_recovery_rule.rs:SyntaxGrammarEnv",
        "The grammar compile-fail fixture needs a stateless environment type.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/unknown_enum_branch_recovery_rule.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/unknown_recovery_rule.rs:SyntaxGrammarEnv",
        "The grammar compile-fail fixture needs a stateless environment type.",
    ),
    (
        "crates/jbotci-syntax-macros/ui/syntax_grammar/fail/unknown_recovery_rule.rs:Token",
        "The grammar test token uses its field types for validity.",
    ),
    (
        "crates/jbotci-syntax/src/fixture_test_support.rs:ExactRecoveryItemCollector",
        "The walker collects zero or more borrowed validated recovery items in visit order.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:FirstGeneratedTokenVisitor",
        "The visitor can hold no token or a borrow of one token.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:FirstRecoveredGeneratedTokenVisitor",
        "The visitor can hold no token or a borrow of one token.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:GeneratedParsedText",
        "The parser result pairs a typed tree with the warnings it collected.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:GeneratedParsedTextAttempt",
        "A parse attempt can supply a trace with either result.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:GeneratedRecoveredParsedText",
        "The recovered result pairs a typed tree with the warnings it collected.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:GeneratedParsedTextRecognitionAttempt",
        "recognition returns either the parsed output or unit failure, plus the optional trace; every combination is valid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:TextPartRecognizer",
        "the private parser comes only from the constructor, and each strict text parser is valid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:GeneratedRecoveryParseSession",
        "The session stores a typed parser and memo state with optional time and sentinel settings.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated.rs:RecognitionOnlyTrial",
        "The accepted prefix length is any sequence index. The directive reconstruction checks it against the current chain.",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:MetadataChunk",
        "Private chunk node inside MetadataBag; iterative Drop drains children via mem::take while MetadataBag enforces the outer non-empty-head invariant.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:AcceptedConstructionTraceStart",
        "Rule-entry trace cursor stores two 0-based vector lengths and whether the entered rule is a struct rule; every combination is valid.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ConstructionTraceSink",
        "Construction trace sink holds an enable flag together with active rule/field stacks and append-only occurrence and emission logs.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:AcceptedParserConstructionTrace",
        "Construction trace pairs zero or more validated rule occurrences with zero or more validated recovery emissions.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:AcceptedRuleParentLink",
        "Parent link stores a 0-based parent occurrence index, 0-based parser field step index, and optional 0-based sequence index.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:ActiveConstructionTraceCapture",
        "The thread-local capture buffer accumulates zero or more prepared tokens and recovery emissions.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:MemoAcceptedConstructionTrace",
        "Memoized construction trace stores shared slices of validated relative rule occurrences and recovery emissions.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/replacement.rs:QuoteNode",
        "The visitor can hold no quote or a borrow of one typed quote.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:MovedRulePath",
        "the containing RulePath variant checks the inner-frame and length invariants; private construction keeps the fields consistent",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:RulePathIter",
        "pending path segments and an optional current chain segment form any valid point of the test iterator",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxDiagnosticObservationRun",
        "an owned observation run is valid in full form and while its iterative drop empties it",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRecoveryCheckpointObservationChildren",
        "an owned checkpoint-child run is valid in full form and while its iterative drop empties it",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRuleObservationChildren",
        "an owned rule-observation child run is valid in full form and while its iterative drop empties it",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxSharedMemoTable",
        "insensitive success and failure maps keyed by rule instance share entries without trial or target coordinates",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxRuleObservationNodeId",
        "a nonzero session-unique rule-observation node identity",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankLabelCollector",
        "a position, emitted labels, next order, and live observation cache form a valid collection state",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankChainPainter",
        "jump links between live chain nodes and a partial rank map form a valid painting state",
    ),
    (
        "apps/jbotci/tests/incomplete_input.rs:HangGuard",
        "the guard stores the reader name and the input of the call in progress, and any pair of strings is a valid note",
    ),
    (
        "apps/jbotci/tests/incomplete_input.rs:ReaderClock",
        "each reader stores its total beside its input times in one value, and any map of those records is a valid report",
    ),
    (
        "apps/jbotci/tests/incomplete_input.rs:ReaderTiming",
        "a total and a list of input times are one record, and any duration with any list is valid",
    ),
];

#[test]
#[requires(true)]
#[ensures(true)]
fn struct_placeholder_invariant_audit_is_current() {
    let found = struct_placeholder_invariants();
    let allowed = allowed_placeholder_keys();

    let unexpected = found.difference(&allowed).cloned().collect::<Vec<_>>();
    let stale = allowed.difference(&found).cloned().collect::<Vec<_>>();

    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "unexpected struct placeholder invariants:\n{}\n\nstale allowlist entries:\n{}",
        unexpected.join("\n"),
        stale.join("\n"),
    );
}

#[requires(true)]
#[ensures(true)]
fn allowed_placeholder_keys() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for (key, reason) in ALLOWED_PLACEHOLDERS {
        assert!(
            !key.is_empty(),
            "placeholder allowlist key must not be empty"
        );
        assert!(
            !reason.is_empty(),
            "placeholder allowlist reason must not be empty"
        );
        assert!(
            keys.insert((*key).to_owned()),
            "duplicate placeholder allowlist key: {key}",
        );
    }
    keys
}

#[requires(true)]
#[ensures(true)]
fn struct_placeholder_invariants() -> BTreeSet<String> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut placeholders = BTreeSet::new();
    for root in ["crates", "apps", "tests", "xtask", "xtask-common"] {
        let source_root = workspace.join(root);
        if source_root.exists() {
            collect_struct_placeholder_invariants(workspace, &source_root, &mut placeholders);
        }
    }
    placeholders
}

#[requires(source_root.exists())]
#[ensures(true)]
fn collect_struct_placeholder_invariants(
    workspace: &Path,
    source_root: &Path,
    placeholders: &mut BTreeSet<String>,
) {
    for entry in WalkDir::new(source_root) {
        let entry = entry.expect("source walk entry should be readable");
        if !entry.file_type().is_file() || entry.path().extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let relative_path = entry
            .path()
            .strip_prefix(workspace)
            .expect("walked path should be under workspace");
        let source = fs::read_to_string(entry.path()).expect("Rust source should be readable");
        scan_rust_source(relative_path, &source, placeholders);
    }
}

#[requires(true)]
#[ensures(true)]
fn scan_rust_source(relative_path: &Path, source: &str, placeholders: &mut BTreeSet<String>) {
    let relative_path = normalized_source_path(relative_path);
    let lines = source.lines().collect::<Vec<_>>();
    let mut pending_placeholder = false;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        if let Some((is_placeholder, next_index)) = invariant_attribute(&lines, index) {
            pending_placeholder |= is_placeholder;
            index = next_index + 1;
            continue;
        }
        if let Some(struct_name) = struct_name(line) {
            if pending_placeholder {
                placeholders.insert(format!("{relative_path}:{struct_name}"));
            }
            pending_placeholder = false;
            index += 1;
            continue;
        }
        if pending_placeholder
            && !line.is_empty()
            && !line.starts_with('#')
            && !line.starts_with("//")
        {
            pending_placeholder = false;
        }
        index += 1;
    }
}

#[requires(true)]
#[ensures(!ret.contains('\\'))]
fn normalized_source_path(relative_path: &Path) -> String {
    relative_path.to_string_lossy().replace('\\', "/")
}

#[requires(index < lines.len())]
#[ensures(true)]
fn invariant_attribute(lines: &[&str], index: usize) -> Option<(bool, usize)> {
    let line = lines[index].trim();
    let (path, inner) = line.strip_prefix("#[")?.split_once('(')?;
    let path = syn::Path::parse_mod_style.parse_str(path).ok()?;
    if bityzba_attribute_name(&path)? != "invariant" {
        return None;
    }
    let mut attribute = String::from(inner);
    let mut end = index;
    while !attribute.contains(")]") && end + 1 < lines.len() {
        end += 1;
        attribute.push_str(lines[end].trim());
    }

    let inner = attribute.strip_suffix(")]").unwrap_or(&attribute).trim();
    Some((inner == "true" || inner.starts_with("true,"), end))
}

#[requires(true)]
#[ensures(true)]
fn struct_name(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word == "struct" {
            let name = words.next()?;
            let name = name.strip_prefix("r#").unwrap_or(name);
            let end = name
                .char_indices()
                .find(|(_, ch)| !(*ch == '_' || ch.is_ascii_alphanumeric()))
                .map_or(name.len(), |(index, _)| index);
            return (end > 0).then_some(&name[..end]);
        }
    }
    None
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_struct_name_and_attribute_are_audited() {
    for attribute in [
        "#[r#invariant(true)]",
        "#[bityzba::invariant(true)]",
        "#[bityzba::r#invariant(true)]",
        "#[::r#bityzba::r#invariant(true)]",
    ] {
        let source = format!("{attribute}\nstruct r#struct {{ r#type: usize }}");
        let mut placeholders = BTreeSet::new();
        scan_rust_source(Path::new("raw.rs"), &source, &mut placeholders);
        assert_eq!(
            placeholders,
            BTreeSet::from(["raw.rs:struct".to_owned()]),
            "{attribute}"
        );
    }
    let source = "#[foo::invariant(true)]\nstruct Unrelated { value: usize }";
    let mut placeholders = BTreeSet::new();
    scan_rust_source(Path::new("raw.rs"), source, &mut placeholders);
    assert!(placeholders.is_empty());
}
