pragma Singleton
import QtQuick
import com.blockworked.Blockstitch 1.0

// Blockloom's block vocabulary, as data: every block's row, the fresh copy the
// palette offers, the sensing reporters, and the groups the sidebar shows.
// Registered with blockstitch's BlockRegistry once, at startup. Adding a
// block means a row here, a prefab, and a palette group entry.
QtObject {
    id: blocks

    // The backend snapshot, and the actor whose canvas is open. Main keeps
    // both current; option lists read them.
    property var appState: null
    readonly property var project: appState && appState.project ? appState.project : null
    readonly property var actor: {
        if (!project || !appState.selected_actor) return null;
        for (const a of project.actors) if (a.id === appState.selected_actor) return a;
        return null;
    }
    readonly property string mode: project ? project.world.mode : "TwoD"
    // Option lists are functions of the state, which BlockRegistry can't
    // watch, so its revision goes up when anything they read changes. Only
    // then: a bump re-evaluates every dropdown on the canvas and the palette.
    readonly property string optionSource: {
        if (!project) return "";
        const names = xs => (xs || []).map(x => x.name);
        return JSON.stringify([mode, names(project.actors), names(project.settings ? project.settings.input.actions : []),
            names(project.globals), names(project.global_lists), names(project.global_dicts),
            actor ? [names(actor.variables), names(actor.lists), names(actor.dicts),
                     actor.components.map(c => [componentName(c), (c.fields || []).map(f => f.name)])] : null]);
    }
    onOptionSourceChanged: BlockRegistry.revision++

    // ─── Fixed option lists (constants.ts) ─────────────────────────────────
    function opts(names) { return names.map(n => ({ value: n, label: n })); }
    readonly property var keyOptions: opts(["space","up arrow","down arrow","left arrow","right arrow","enter","escape","shift","control","alt","tab","backspace","back"]
        .concat("abcdefghijklmnopqrstuvwxyz".split("")).concat("0123456789".split("")))
    // The atmosphere slot's readings, spelled as `AtmosphereSense::field` takes them.
    readonly property var atmosphereOptions: opts(["sun x","sun y","sun z","sun brightness","wind x","wind y","wind z","wind speed","wind gust","wind direction","storm","fog density","cloud cover","rain","snow","wetness","temperature","exposure","luminance","hdr","peak brightness","ray tracing","ray tracing available","aurora","lightning","time of day","sun elevation"])
    readonly property var grabPhaseOptions: [{value:"Grabbed",label:"grabbed"},{value:"Released",label:"let go"}]
    readonly property var motorEventOptions: [{value:"Jump",label:"jump"},{value:"Land",label:"land"},{value:"LeftGround",label:"leave the ground"},{value:"HeadHit",label:"hit my head"},{value:"StanceChanged",label:"change stance"}]
    readonly property var particleEventOptions: [{value:"Spawn",label:"spawn"},{value:"Die",label:"die"},{value:"Collide",label:"collide"}]
    readonly property var playerKeyOptions: opts(["left arrow","right arrow","up arrow","down arrow","space"])
    readonly property var axisOptions: [{value:"X",label:"x"},{value:"Y",label:"y"},{value:"Z",label:"z"}]
    readonly property var bodyOptions: [{value:"None",label:"none (blocks only)"},{value:"Static",label:"static"},{value:"Dynamic",label:"dynamic"},{value:"Kinematic",label:"kinematic"}]
    readonly property var triggerOptions: [{value:"false",label:"solid"},{value:"true",label:"a trigger"}]
    readonly property var layerOptions: opts(["1","2","3","4","5","6","7","8"])
    readonly property var cameraViewOptions: [{value:"Follow",label:"follow"},{value:"FirstPerson",label:"first person"},{value:"ThirdPerson",label:"third person"}]
    readonly property var visibleOptions: [{value:"true",label:"show"},{value:"false",label:"hide"}]
    readonly property var mouseLockOptions: [{value:"true",label:"lock"},{value:"false",label:"unlock"}]
    readonly property var uiAnchorOptions: [{value:"TopLeft",label:"top left"},{value:"Top",label:"top"},{value:"TopRight",label:"top right"},{value:"Left",label:"left"},{value:"Center",label:"centre"},{value:"Right",label:"right"},{value:"BottomLeft",label:"bottom left"},{value:"Bottom",label:"bottom"},{value:"BottomRight",label:"bottom right"}]
    readonly property var uiPropOptions: [{value:"Text",label:"text"},{value:"TextColor",label:"text color"},{value:"TextSize",label:"text size"},{value:"Background",label:"background"},{value:"Width",label:"width"},{value:"Height",label:"height"},{value:"Visible",label:"visible"},{value:"CornerRadius",label:"corner radius"},{value:"Padding",label:"padding"},{value:"Modal",label:"modal"},{value:"Min",label:"min"},{value:"Max",label:"max"},{value:"Value",label:"value"},{value:"Step",label:"step"},{value:"Allow",label:"allow"},{value:"MaxLength",label:"max length"},{value:"Layout",label:"Layout"},{value:"Style",label:"Style"},{value:"Bind",label:"Bind"},{value:"Items",label:"Items"},{value:"Scroll",label:"Scroll"},{value:"SelectedIndex",label:"SelectedIndex"},{value:"Theme",label:"Theme"},{value:"Enabled",label:"Enabled"},{value:"Tooltip",label:"Tooltip"},{value:"WorldActor",label:"WorldActor"},{value:"Transition",label:"Transition"},{value:"Opacity",label:"opacity"},{value:"OffsetX",label:"offset x"},{value:"OffsetY",label:"offset y"},{value:"Rotation",label:"rotation"}]
    readonly property var modalOptions: [{value:"false",label:"floating"},{value:"true",label:"modal"}]
    readonly property var onOffOptions: [{value:"true",label:"on"},{value:"false",label:"off"}]
    readonly property var enableOptions: [{value:"true",label:"enable"},{value:"false",label:"disable"}]
    readonly property var uiThemeOptions: [{value:"Dark",label:"dark"},{value:"Light",label:"light"},{value:"HighContrast",label:"high contrast"}]
    readonly property var waterOptions: [{value:"Level",label:"level"},{value:"Chop",label:"chop"},{value:"Foam",label:"foam"}]
    readonly property var rayHitsOptions: [{value:"Nearest",label:"nearest"},{value:"Every",label:"every hit"}]
    readonly property var triggerPolicyOptions: [{value:"UseGlobal",label:"project default"},{value:"Ignore",label:"ignore triggers"},{value:"Include",label:"hit triggers"}]
    readonly property var hitNumberOptions: opts(["count","overflowed","tick","x","y","z","normal x","normal y","normal z","distance","fraction","started inside","is trigger","part"])
    readonly property var hitTextOptions: opts(["actor","actor id","body","collider","error"])
    readonly property var controllerNumberOptions: opts(["grounded","flags","sides","above","below","moved x","moved y","moved z","asked x","asked y","asked z","velocity x","velocity y","velocity z","fall speed","recovered","stepped","skipped","hit count","hit x","hit y","hit z","normal x","normal y","normal z","hit length","radius","height","tick"])
    readonly property var controllerTextOptions: opts(["actor","body","collider","error"])
    readonly property var moveModeOptions: [{value:"Move",label:"by"},{value:"Simple",label:"at speed"}]
    readonly property var controllerPropertyOptions: [{value:"Enabled",label:"enabled"},{value:"Radius",label:"radius"},{value:"Height",label:"height"},{value:"SlopeLimit",label:"slope limit"},{value:"StepOffset",label:"step offset"},{value:"SkinWidth",label:"skin width"},{value:"MinMoveDistance",label:"minimum move"},{value:"DetectCollisions",label:"detect collisions"},{value:"OverlapRecovery",label:"overlap recovery"}]
    readonly property var motorNumberOptions: opts(["grounded","rising","falling","landed","jumped","left ground","hit head","changed stance","crouching","on wall","wall normal x","wall normal y","speed","desired speed","vertical speed","can jump","jumps used","jumps left","slope","ground normal x","ground normal y","ground normal z","knockback","walk speed","jump height","enabled"])
    readonly property var motorTextOptions: opts(["state","support","owner","warning"])
    readonly property var jointActionOptions: [{value:"MotorSpeed",label:"turn motor at speed"},{value:"MotorTarget",label:"drive motor to"},{value:"MotorForce",label:"limit motor force to"},{value:"MotorOff",label:"stop motor"},{value:"Stiffness",label:"set stiffness to"},{value:"Damping",label:"set damping to"},{value:"Enable",label:"switch on"},{value:"Disable",label:"switch off"},{value:"Break",label:"break"}]
    readonly property var jointNumberOptions: opts(["angle","position","speed","force","torque","broken","enabled","count"])
    readonly property var motorActionOptions: [{value:"Intent",label:"steer"},{value:"Jump",label:"jump"},{value:"JumpRelease",label:"let go of jump"},{value:"SprintOn",label:"start sprinting"},{value:"SprintOff",label:"stop sprinting"},{value:"CrouchOn",label:"start crouching"},{value:"CrouchOff",label:"stop crouching"},{value:"Push",label:"push"},{value:"Stop",label:"stop"}]
    readonly property var motorPropertyOptions: [{value:"Enabled",label:"enabled"},{value:"WalkSpeed",label:"walk speed"},{value:"SprintSpeed",label:"sprint speed"},{value:"CrouchSpeed",label:"crouch speed"},{value:"Acceleration",label:"acceleration"},{value:"Braking",label:"braking"},{value:"AirAcceleration",label:"air acceleration"},{value:"AirControl",label:"air control"},{value:"TurnSpeed",label:"turn speed"},{value:"GravityScale",label:"gravity scale"},{value:"TerminalSpeed",label:"terminal speed"},{value:"JumpHeight",label:"jump height"},{value:"MaxJumps",label:"max jumps"},{value:"CoyoteTime",label:"coyote time"},{value:"JumpBuffer",label:"jump buffer"},{value:"SlideOnSteep",label:"slide on steep"}]
    readonly property var forceModeOptions: [{value:"Force",label:"force (N)"},{value:"Acceleration",label:"acceleration"},{value:"Impulse",label:"impulse"},{value:"VelocityChange",label:"velocity change"}]
    readonly property var contactPhaseOptions: [{value:"Enter",label:"start touching"},{value:"Stay",label:"keep touching"},{value:"Exit",label:"stop touching"}]
    readonly property var contactScopeOptions: [{value:"Any",label:"any touch"},{value:"Collision",label:"solid"},{value:"Trigger",label:"trigger"}]
    readonly property var parallaxAxisOptions: [{value:"Both",label:"both axes"},{value:"X",label:"x"},{value:"Y",label:"y"}]
    readonly property var windOptions: [{value:"Direction",label:"direction"},{value:"Speed",label:"speed"},{value:"Gust",label:"gust"},{value:"Storm",label:"storm"}]
    readonly property var cloudLayerOptions: [{value:"Coverage",label:"coverage"},{value:"Opacity",label:"opacity"},{value:"Contrast",label:"contrast"},{value:"Altitude",label:"altitude"},{value:"Spin",label:"spin"}]
    readonly property var cloudOptions: [{value:"Coverage",label:"coverage"},{value:"Density",label:"density"},{value:"Type",label:"type"}]
    readonly property var precipitationOptions: [{value:"Rain",label:"rain"},{value:"Snow",label:"snow"}]
    readonly property var reverbPresetOptions: [{value:"Off",label:"off"},{value:"Small room",label:"a small room"},{value:"Hall",label:"a hall"},{value:"Cave",label:"a cave"},{value:"Cathedral",label:"a cathedral"},{value:"Tunnel",label:"a tunnel"},{value:"Underwater",label:"underwater"}]
    readonly property var soundBusOptions: [{value:"Master",label:"master"},{value:"Music",label:"music"},{value:"Sfx",label:"sound effects"}]
    readonly property var soundLoopOptions: [{value:"false",label:"once"},{value:"true",label:"loop"}]
    readonly property var easingOptions: opts(["Linear","EaseIn","EaseOut","EaseInOut","Bounce","Elastic"])
    readonly property var loopModeOptions: opts(["Once","Loop","PingPong"])
    readonly property var gamepadButtonOptions: opts(["South","East","North","West","C","Z","LeftTrigger","LeftTrigger2","RightTrigger","RightTrigger2","Select","Start","Mode","LeftThumb","RightThumb","DPadUp","DPadDown","DPadLeft","DPadRight"])
    readonly property var gamepadAxisOptions: opts(["LeftStickX","LeftStickY","LeftZ","RightStickX","RightStickY","RightZ"])
    readonly property var mouseButtonOptions: opts(["left","right","middle"])

    // ─── Names the open actor can see (types.ts) ───────────────────────────
    // Its own first, then the project's shared ones it doesn't shadow.
    function scoped(own, shared) {
        const mine = (own || []).map(x => x.name).sort((a, b) => a.localeCompare(b));
        const theirs = (shared || []).map(x => x.name).filter(n => mine.indexOf(n) < 0).sort((a, b) => a.localeCompare(b));
        return mine.concat(theirs);
    }
    // The first variable, list and dict, as one string so a palette block
    // built from them is rebuilt only when one of those changes.
    readonly property string firstNames: JSON.stringify([variableNames()[0] || "", listNames()[0] || "", dictNames()[0] || ""])
    function firstName(i) { return JSON.parse(firstNames)[i]; }
    function variableNames() { return scoped(actor ? actor.variables : [], project ? project.globals : []); }
    function listNames() { return scoped(actor ? actor.lists : [], project ? project.global_lists : []); }
    function dictNames() { return scoped(actor ? actor.dicts : [], project ? project.global_dicts : []); }
    // Lists/dicts with the actor's own shadowing a shared one of the same name.
    function visibleCollections(own, shared) {
        const mine = own || [];
        return mine.concat((shared || []).filter(s => !mine.some(o => o.name === s.name)));
    }
    function componentName(c) { return c.component === "Custom" ? c.name : c.component; }
    function customComponents() { return (actor ? actor.components : []).filter(c => c.component === "Custom"); }

    function actorOptions(withMouse) {
        const list = (project ? project.actors : []).map(a => ({ value: a.name, label: a.name }));
        return withMouse ? list.concat([{ value: "mouse", label: "the mouse" }]) : list;
    }
    function actionOptions() {
        const actions = project && project.settings ? project.settings.input.actions : [];
        return actions.length ? actions.map(a => ({ value: a.name, label: a.name })) : [{ value: "Jump", label: "Jump" }];
    }
    function attachableOptions() {
        const held = (actor ? actor.components : []).map(componentName);
        const extra = ["Look","Render","Body","Joint","Brain","Camera","Material","Emitter","Trail","Light","Animation","Volume","Probe","Persist"].filter(n => held.indexOf(n) < 0);
        return opts(held.filter(n => n !== "Place" && n !== "Script").concat(extra));
    }
    function detachableOptions() { return opts((actor ? actor.components : []).map(componentName).filter(n => n !== "Place")); }
    function componentFieldOptions(ins) {
        const chosen = ins && typeof ins.component === "string" ? ins.component : "";
        const c = customComponents().find(x => x.name === chosen);
        return opts(c ? c.fields.map(f => f.name) : []);
    }

    // ─── Row pieces (blockFields.ts) ───────────────────────────────────────
    function is3d() { return blocks.mode === "ThreeD"; }
    function lb(text, only3d) { return only3d ? { kind: "label", text: text, when: is3d } : { kind: "label", text: text }; }
    function slot(field, key, extra) { return Object.assign({ kind: "value", field: field, key: key }, extra || {}); }
    function dd(key, options, extra) { return Object.assign({ kind: "dropdown", key: key, options: options }, extra || {}); }
    function field(key, placeholder) { return { kind: "text", key: key, placeholder: placeholder }; }
    function flag(key, options) {
        return dd(key, options, { encode: c => c === "true", decode: v => (v === true ? "true" : "false") });
    }
    function flagDefaultTrue(key, options) {
        return dd(key, options, { encode: c => c === "true", decode: v => (v === false ? "false" : "true") });
    }
    function vector(prefix, fields, keys) {
        return [lb(prefix + " x:"), slot(fields[0], keys[0]), lb("y:"), slot(fields[1], keys[1]), lb("z:", true), slot(fields[2], keys[2], { when: is3d })];
    }
    function placement() {
        return [lb("at"), dd("anchor", uiAnchorOptions), lb("+ x:"), slot("UiX", "x"), lb("y:"), slot("UiY", "y"),
                lb("size"), slot("UiWidth", "width"), lb("x"), slot("UiHeight", "height"), lb("in"), slot("UiParent", "parent")];
    }
    function showRow(verb, contentKey, extra) {
        return [lb(verb), slot("UiId", "element")].concat(contentKey ? [slot("UiContent", contentKey)] : []).concat(extra || []).concat(placement());
    }
    function positionAxes() { return is3d() ? axisOptions : axisOptions.filter(a => a.value !== "Z"); }
    function rotationAxes() { return is3d() ? axisOptions : axisOptions.filter(a => a.value === "Z"); }
    function varD() { return dd("name", () => opts(variableNames()), { placeholder: "variable" }); }
    function listD() { return dd("name", () => opts(listNames()), { placeholder: "list" }); }
    function dictD() { return dd("name", () => opts(dictNames()), { placeholder: "dict" }); }

    readonly property var icons: ({
        Fracture:"hammer", Splash:"droplets", PuffSmoke:"cloud", SpawnDecal:"stamp", FadeDecals:"eraser",
        WhenStarted:"flag", WhenKeyPressed:"keyboard", WhenActionPressed:"gamepad-2", WhenTouched:"pointer", WhenClicked:"mouse-pointer-click",
        WhenQualityDrops:"gauge", SetRenderSetting:"gauge", SetLook2d:"lamp", WhenCollision:"crosshair", WhenMessage:"radio", WhenTestRuns:"flask-conical", WhenPlayerJoins:"user-plus", WhenPlayerLeaves:"user-minus", WhenCloned:"copy", WhenParticles:"sparkles", WhenMotor:"footprints", WhenGrabbed:"hand", WhenAnimationMarker:"flag", WhenEnterRoom:"square-dashed", WhenUiEvent:"square-mouse-pointer", WhenWeather:"cloud", WhenSprouts:"sprout", WhenUiClicked:"square-mouse-pointer", WhenUiChanged:"sliders-horizontal",
        BlockHeader:"blocks", Move:"arrow-right", GoTo:"move", NavigateTo:"navigation", ChangePosition:"move-3d", Glide:"wind", TweenScale:"maximize", TweenRotation:"rotate-cw", TweenColor:"palette", StopTweens:"square", PlayAnimation:"play", StopAnimation:"square", SetAnimationSpeed:"gauge", FireAnimationTrigger:"zap", SetRigSlot:"git-branch", SetSlotTint:"palette", SetIkTarget:"crosshair", SetSpriteDial:"sliders-horizontal", Turn:"rotate-cw",
        SetRotation:"rotate-cw", PointTowards:"target", SetScale:"maximize", SetBody:"boxes", SetTrigger:"ghost", SetCollisionLayer:"layers",
        SetCollisionMask:"filter", ApplyImpulse:"zap", AddForce:"arrow-right", AddTorque:"rotate-cw", ControllerMove:"footprints", SetController:"sliders-horizontal", MotorAct:"person-standing", SetMotor:"gauge", JointAct:"link", CastRay:"crosshair", CastBall:"circle-dot", OverlapBall:"search", FindClosest:"target", SetVelocity:"trending-up", SetGravity:"cloud", SetDensity:"weight", SetMass:"weight",
        Say:"message-square", SetVisible:"eye", SetColor:"palette", SetExposure:"sun", SetLightIntensity:"zap", SetEmissiveStrength:"sparkles", SetHdrOutput:"monitor", SetPeakBrightness:"sun", EnableVolume:"box", SetVolumeWeight:"weight", CaptureProbes:"aperture", SetShadowDistance:"sun-dim", SetLightShadows:"lamp", SetRayTracing:"sparkles", SetGiBounces:"repeat", SetGiSamples:"layers", SetFogDensity:"cloud", SetAurora:"moon", StrikeLightning:"zap", SetLightningRate:"wind", SetWind:"wind", SetCloudDrift:"cloud", SetClouds:"cloud", SetCloudLayer:"layers", SetWater:"wind", SetMoisture:"droplet", SetTimeOfDay:"clock", AdvanceTime:"clock", SetPrecipitation:"cloud-rain", BlendWeather:"cloud", PaintTile:"palette", SetParallax:"layers", BurstParticles:"sparkles", SetEmitterDial:"sliders-horizontal", SetTrailEnabled:"wind", SetEmitterPlaying:"play", PlaySound:"volume-2", PlaySoundAt:"map-pin", StopSound:"square", StopEmitterSound:"square", RetuneEmitterSound:"volume-2", SetScoreIntensity:"music",
        SetSoundVolume:"volume-1", SetSoundPitch:"music", SetBusVolume:"sliders-horizontal", SetReverb:"waves", MuffleUnderwater:"volume-1", SetComponentField:"panels-top-left",
        SetCameraView:"camera", SetCameraPitch:"video", SetCameraFov:"video", AttachComponent:"plus", DetachComponent:"x", SetParent:"link",
        CreateClone:"copy", CreateActor:"sparkles", DeleteActor:"trash-2", Wait:"clock", WaitUntil:"hand", If:"git-branch", IfElse:"git-fork",
        Repeat:"repeat", Forever:"infinity", While:"repeat", EscapeLoop:"log-out", ContinueLoop:"skip-forward", Broadcast:"radio", StopAll:"octagon",
        SwitchScene:"layers", WhenSceneStarts:"play", WhenSceneEnds:"square", PlayCutscene:"video", SkipCutscene:"skip-forward", CameraShake:"zap", SetTimeScale:"timer", Hitstop:"square", SetLetterbox:"eye", FadeScreen:"square", WhenCutsceneSignal:"flag", WhenCutsceneEnds:"square",
        SetMouseLocked:"lock", RumbleGamepad:"vibrate", BindAction:"keyboard", ClearActionBindings:"eraser", ShowPanel:"layout-panel-top",
        ShowLabel:"type", ShowButton:"square-mouse-pointer", ShowImage:"image", ShowInput:"text-cursor-input", ShowSlider:"sliders-horizontal",
        ShowWidget:"layout-grid", ShowToggle:"toggle-left", ShowList:"list-checks", SetUiTheme:"palette", BindUi:"list-checks", SetUiItems:"list-checks", ScrollUi:"list-checks", SetElementTheme:"list-checks", SetUiProp:"list-checks", HideElement:"eye", HideAllUi:"eye", OpenScreen:"app-window", CloseScreen:"app-window",
        DeleteElement:"trash-2", FocusElement:"text-select", ClearFocus:"text-select", PauseGame:"pause", ResumeGame:"play", SetVariable:"asterisk",
        ChangeVariable:"trending-up", SaveVariable:"save", ClearSavedVariable:"trash-2", SwitchSaveSlot:"save", DeleteSaveSlot:"trash-2", SetLanguage:"languages", AddToList:"plus", DeleteOfList:"trash-2",
        DeleteAllOfList:"trash-2", ShiftList:"arrow-left", InsertIntoList:"plus", ReplaceItemOfList:"repeat", ReverseList:"rotate-cw",
        LoadJsonIntoList:"braces", SetDictValue:"book-plus", DeleteDictKey:"trash-2", DeleteAllOfDict:"trash-2", LoadJsonIntoDict:"braces",
        CallBlock:"blocks", BranchCallBlock:"blocks", RunBranch:"git-branch", Return:"corner-down-right", PluginBlock:"plug-zap", WhenPlugin:"plug-zap", Verb:"blocks"
    })

    function buildRows() {
        // Trigger labels are capitals, as every Blockworked editor writes them.
        const upper = pieces => pieces.map(p => p.kind === "label" ? Object.assign({}, p, { text: p.text.toUpperCase() }) : p);
        const header = (head) => ({ shape: "header", head: typeof head === "function" ? head : upper(head) });
        const cap = (head) => ({ shape: "cap", head: head });
        const row = (head) => ({ head: head });
        const r = {
            // Events
            WhenStarted: header([lb("when the project starts")]),
            WhenKeyPressed: header([lb("when"), dd("key", keyOptions), lb("pressed")]),
            WhenActionPressed: header([lb("when action"), dd("action", actionOptions, { placeholder: "action" }), lb("pressed")]),
            WhenTouched: header([lb("when the screen is touched")]),
            WhenClicked: header([lb("when I am clicked")]),
            WhenCollision: header([lb("when I"), dd("phase", contactPhaseOptions), dd("with", () => [{ value: "", label: "anything" }].concat(actorOptions(false)), { placeholder: "anything" }), lb("as"), dd("scope", contactScopeOptions)]),
            WhenMessage: header([lb("when I get"), field("name", "message")]),
            WhenTestRuns: header([lb("when test"), field("name", "test name"), lb("runs")]),
            WhenPlayerJoins: header([lb("when player"), field("player", "any"), lb("joins")]),
            WhenPlayerLeaves: header([lb("when player"), field("player", "any"), lb("leaves")]),
            WhenCloned: header([lb("when I start as a clone")]),
            WhenMotor: header([lb("when I"), dd("event", () => motorEventOptions)]),
            WhenGrabbed: header([lb("when I'm"), dd("phase", () => grabPhaseOptions), lb("in VR")]),
            WhenParticles: header([lb("when my particles"), dd("event", () => particleEventOptions)]),
            WhenUiEvent: header([lb("when"), field("element", "element id"), dd("event", () => opts(["press", "release", "hover", "leave", "drag", "scroll", "focus"]))]),
            WhenUiClicked: header([lb("when"), field("element", "element id"), lb("clicked")]),
            WhenUiChanged: header([lb("when"), field("element", "element id"), lb("changed")]),
            WhenAnimationEnds: header([lb("when animation"), field("clip", "clip name (empty for any)"), lb("ends")]),
            WhenAnimationMarker: header([lb("when animation reaches marker"), field("marker", "marker (empty for any)")]),
            WhenEnterRoom: header([lb("when I enter room"), field("room", "room (empty for any)")]),
            WhenWeather: header([lb("when weather becomes"), field("weather", "weather (empty for any)")]),
            WhenSprouts: header([lb("when"), field("actor", "actor (empty for me)"), lb("sprouts")]),
            WhenSceneStarts: header([lb("when scene starts")]),
            WhenSceneEnds: header([lb("when scene ends")]),
            WhenCutsceneSignal: header([lb("when cutscene signal"), field("signal", "signal (empty for any)")]),
            WhenCutsceneEnds: header([lb("when cutscene ends")]),
            Broadcast: row([lb("broadcast"), field("name", "message")]),
            SwitchScene: row([lb("switch scene to"), slot("SceneName", "scene"), lb("with transition"), slot("SceneTransition", "transition")]),
            PlayCutscene: row([lb("play cutscene"), slot("CutsceneName", "cutscene")]),
            SkipCutscene: row([lb("skip cutscene")]),
            CameraShake: row([lb("shake camera by"), slot("ShakeAmount", "amount")]),
            SetTimeScale: row([lb("set time scale to"), slot("TimeScale", "scale")]),
            Hitstop: row([lb("hitstop"), slot("HitstopFrames", "frames"), lb("frames")]),
            SetLetterbox: row([lb("set letterbox to"), slot("LetterboxBars", "on")]),
            FadeScreen: row([lb("fade screen to"), slot("FadeColor", "color")]),
            // Motion
            Move: row([lb("move"), slot("MoveSteps", "steps"), lb("steps")]),
            GoTo: row(vector("go to", ["GoToX","GoToY","GoToZ"], ["x","y","z"])),
            NavigateTo: row(vector("navigate to", ["NavigateX","NavigateY","NavigateZ"], ["x","y","z"]).concat([lb("at speed"), slot("NavigateSpeed", "speed")])),
            ChangePosition: row([lb("change"), dd("axis", positionAxes), lb("by"), slot("ChangeByAmount", "by")]),
            Glide: row([lb("glide"), slot("GlideSeconds", "seconds"), lb("secs to x:"), slot("GlideX", "x"), lb("y:"), slot("GlideY", "y"), lb("z:", true), slot("GlideZ", "z", { when: is3d }), dd("easing", easingOptions)]),
            TweenScale: row([lb("tween size to"), slot("TweenFactor", "factor"), lb("in"), slot("TweenSeconds", "seconds"), lb("secs"), dd("easing", easingOptions)]),
            TweenRotation: row([lb("tween"), dd("axis", rotationAxes, { when: is3d }), lb("rotation to"), slot("TweenDegrees", "degrees"), lb("deg in"), slot("TweenSeconds", "seconds"), lb("secs"), dd("easing", easingOptions)]),
            TweenColor: row([lb("tween color to"), slot("TweenColor", "color"), lb("in"), slot("TweenSeconds", "seconds"), lb("secs"), dd("easing", easingOptions)]),
            StopTweens: row([lb("stop my tweens")]),
            Turn: row([lb("turn"), dd("axis", rotationAxes, { when: is3d }), lb("by"), slot("TurnDegrees", "degrees"), lb("degrees")]),
            SetRotation: row([lb("point"), dd("axis", rotationAxes, { when: is3d }), lb("in direction"), slot("RotationDegrees", "degrees")]),
            PointTowards: row([lb("point towards"), dd("target", () => actorOptions(true))]),
            SetScale: row([lb("set size to"), slot("ScaleFactor", "factor")]),
            // Physics
            SetBody: row([lb("set body to"), dd("body", bodyOptions)]),
            ApplyImpulse: row(vector("push", ["ImpulseX","ImpulseY","ImpulseZ"], ["x","y","z"])),
            AddForce: row([lb("add force"), dd("mode", forceModeOptions), lb("x:"), slot("ForceX", "x"), lb("y:"), slot("ForceY", "y"), lb("z:", true), slot("ForceZ", "z", { when: is3d })]),
            CastRay: row([lb("cast ray"), dd("hits", rayHitsOptions), dd("triggers", triggerPolicyOptions), lb("from x:"), slot("QueryFromX", "from_x"), lb("y:"), slot("QueryFromY", "from_y"), lb("z:", true), slot("QueryFromZ", "from_z", { when: is3d }), lb("to x:"), slot("QueryToX", "to_x"), lb("y:"), slot("QueryToY", "to_y"), lb("z:", true), slot("QueryToZ", "to_z", { when: is3d })]),
            CastBall: row([lb("cast ball of radius"), slot("QueryRadius", "radius"), dd("triggers", triggerPolicyOptions), lb("from x:"), slot("QueryFromX", "from_x"), lb("y:"), slot("QueryFromY", "from_y"), lb("z:", true), slot("QueryFromZ", "from_z", { when: is3d }), lb("to x:"), slot("QueryToX", "to_x"), lb("y:"), slot("QueryToY", "to_y"), lb("z:", true), slot("QueryToZ", "to_z", { when: is3d })]),
            OverlapBall: row([lb("find everything in ball of radius"), slot("QueryRadius", "radius"), dd("triggers", triggerPolicyOptions), lb("at x:"), slot("QueryFromX", "x"), lb("y:"), slot("QueryFromY", "y"), lb("z:", true), slot("QueryFromZ", "z", { when: is3d })]),
            FindClosest: row([lb("find closest within"), slot("QueryRadius", "range"), dd("triggers", triggerPolicyOptions), lb("of x:"), slot("QueryFromX", "x"), lb("y:"), slot("QueryFromY", "y"), lb("z:", true), slot("QueryFromZ", "z", { when: is3d })]),
            ControllerMove: row([lb("move controller"), dd("mode", moveModeOptions), lb("x:"), slot("ControllerX", "x"), lb("y:"), slot("ControllerY", "y"), lb("z:", true), slot("ControllerZ", "z", { when: is3d })]),
            MotorAct: row([lb("motor"), dd("action", motorActionOptions), lb("x:"), slot("ControllerX", "x"), lb("y:"), slot("ControllerY", "y"), lb("z:", true), slot("ControllerZ", "z", { when: is3d })]),
            JointAct: row([lb("joint"), field("joint", "name"), dd("action", jointActionOptions), lb("value"), slot("JointValue", "value")]),
            SetMotor: row([lb("set motor"), dd("property", motorPropertyOptions), lb("to"), slot("ControllerValue", "value")]),
            SetController: row([lb("set controller"), dd("property", controllerPropertyOptions), lb("to"), slot("ControllerValue", "value")]),
            AddTorque: row([lb("add torque"), dd("mode", forceModeOptions), lb("x:", true), slot("ForceX", "x", { when: is3d }), lb("y:", true), slot("ForceY", "y", { when: is3d }), lb("z:"), slot("ForceZ", "z")]),
            SetVelocity: row(vector("set velocity", ["VelocityX","VelocityY","VelocityZ"], ["x","y","z"])),
            SetGravity: row(vector("set world gravity", ["GravityX","GravityY","GravityZ"], ["x","y","z"])),
            SetDensity: row([lb("set density to"), slot("Density", "density")]),
            SetMass: row([lb("set mass to"), slot("Mass", "mass")]),
            SetTrigger: row([lb("make me"), flag("trigger", triggerOptions)]),
            SetCollisionLayer: row([lb("set my collision layer to"), slot("TriggerLayer", "layer")]),
            SetCollisionMask: row([lb("set my collision mask to"), slot("TriggerMask", "mask")]),
            // Looks
            Say: row([lb("say"), slot("SayText", "text")]),
            SetVisible: row([flagDefaultTrue("visible", visibleOptions), lb("myself")]),
            SetColor: row([lb("set color to"), slot("ColorText", "color")]),
            WhenQualityDrops: header([lb("when quality drops")]),
            SetLook2d: row([lb("set"), dd("dial", () => [{ value: "AmbientLight", label: "ambient light" }, { value: "AmbientColor", label: "ambient color" }, { value: "Pixelation", label: "pixelation" }, { value: "Levels", label: "color levels" }, { value: "Dither", label: "dither" }, { value: "Outline", label: "outline" }, { value: "Scanlines", label: "scanlines" }, { value: "Curvature", label: "screen curve" }, { value: "Vignette", label: "vignette" }, { value: "Zoom", label: "camera zoom" }, { value: "ZoomHeight", label: "camera view height" }, { value: "Rotation", label: "camera roll" }, { value: "Shake", label: "camera shake" }, { value: "Hitstop", label: "hitstop seconds" }, { value: "BoundsLeft", label: "camera left bound" }, { value: "BoundsRight", label: "camera right bound" }, { value: "BoundsBottom", label: "camera bottom bound" }, { value: "BoundsTop", label: "camera top bound" }, { value: "LockX", label: "lock camera x" }, { value: "LockY", label: "lock camera y" }, { value: "PixelSnap", label: "camera pixel snap" }, { value: "Flash", label: "screen flash seconds" }, { value: "FlashColor", label: "screen flash color" }, { value: "Cover", label: "screen cover (0-1)" }, { value: "CoverKind", label: "screen cover kind" }, { value: "CoverColor", label: "screen cover color" }, { value: "CoverTime", label: "screen cover seconds" }]), lb("to"), slot("Look2dValue", "value")]),
            SetRenderSetting: row([lb("set"), dd("setting", () => ["Quality", "ResolutionScale", "Upscaler", "DlssMode", "VrEdges", "VrMode", "VrRefreshHz"].map(v => ({ value: v, label: ({Quality:"quality", ResolutionScale:"resolution scale", Upscaler:"upscaler", DlssMode:"DLSS mode", VrEdges:"VR edges", VrMode:"VR graphics mode", VrRefreshHz:"VR refresh rate (Hz)"})[v] }))), lb("to"), slot("RenderSettingValue", "value")]),
            SetExposure: row([lb("set exposure to"), slot("ExposureEv", "ev"), lb("EV")]),
            SetLightIntensity: row([lb("set my light to"), slot("LightIntensity", "intensity"), lb("lumens")]),
            SetEmissiveStrength: row([lb("set my glow to"), slot("EmissiveStrength", "strength")]),
            SetHdrOutput: row([lb("turn HDR output"), flagDefaultTrue("enabled", onOffOptions)]),
            SetPeakBrightness: row([lb("set peak brightness to"), slot("PeakNits", "nits"), lb("nits")]),
            EnableVolume: row([flagDefaultTrue("enabled", enableOptions), lb("volume"), slot("VolumeTarget", "volume")]),
            SetVolumeWeight: row([lb("set weight of volume"), slot("VolumeTarget", "volume"), lb("to"), slot("VolumeWeight", "weight")]),
            CaptureProbes: row([lb("capture probes")]),
            SetShadowDistance: row([lb("set shadow distance to"), slot("ShadowDistance", "distance"), lb("m")]),
            SetLightShadows: row([lb("turn my light's shadows"), flagDefaultTrue("enabled", onOffOptions)]),
            SetRayTracing: row([lb("turn ray tracing"), flagDefaultTrue("enabled", onOffOptions)]),
            SetGiBounces: row([lb("set GI bounces to"), slot("GiBounces", "bounces")]),
            SetGiSamples: row([lb("set GI samples to"), slot("GiSamples", "samples")]),
            SetFogDensity: row([lb("set fog density to"), slot("FogDensity", "density"), lb("per m")]),
            SetAurora: row([lb("set aurora to KP"), slot("AuroraKp", "kp")]),
            StrikeLightning: row(vector("strike lightning at", ["LightningX","LightningY","LightningZ"], ["x","y","z"])),
            Fracture: row([lb("fracture"), slot("FractureTarget", "target")]),
            Splash: row(vector("splash at", ["FxX","FxY","FxZ"], ["x","y","z"]).concat([lb("radius"), slot("FxRadius", "radius"), lb("strength"), slot("FxStrength", "strength")])),
            PuffSmoke: row(vector("puff smoke at", ["FxX","FxY","FxZ"], ["x","y","z"]).concat([lb("radius"), slot("FxRadius", "radius"), lb("density"), slot("FxStrength", "strength")])),
            SpawnDecal: row([lb("spawn decal"), dd("preset", () => opts(["Blood","Footprint","FreshScorch"]))].concat(
                vector("at", ["DecalX","DecalY","DecalZ"], ["x","y","z"]),
                vector("normal", ["DecalNormalX","DecalNormalY","DecalNormalZ"], ["nx","ny","nz"]),
                [lb("size"), slot("DecalSize", "size"), lb("life"), slot("DecalLifetime", "lifetime"), lb("fade"), slot("DecalFade", "fade")])),
            FadeDecals: row(vector("fade decals at", ["DecalX","DecalY","DecalZ"], ["x","y","z"]).concat(
                [lb("in radius"), slot("DecalRadius", "radius"), lb("over"), slot("DecalSeconds", "seconds"), lb("seconds")])),
            SetLightningRate: row([lb("set lightning storm to"), slot("LightningRate", "rate"), lb("strikes a minute")]),
            SetWind: row([lb("set wind"), dd("property", windOptions), lb("to"), slot("WindValue", "value")]),
            SetClouds: row([lb("set clouds"), dd("property", cloudOptions), lb("to"), slot("CloudValue", "value")]),
            SetTimeOfDay: row([lb("set time of day to"), slot("TimeOfDay", "time")]),
            AdvanceTime: row([lb("advance time by"), slot("AdvanceHours", "hours"), lb("hours")]),
            SetPrecipitation: row([lb("set"), dd("property", precipitationOptions), lb("to"), slot("PrecipitationValue", "value")]),
            BlendWeather: row([lb("blend weather to"), slot("BlendWeatherName", "weather"), lb("over"), slot("BlendWeatherSeconds", "seconds"), lb("seconds")]),
            SetWater: row([lb("set water"), dd("property", waterOptions), lb("to"), slot("WaterValue", "value")]),
            SetMoisture: row([lb("set moisture of"), slot("MoistureActor", "actor"), lb("to"), slot("MoistureValue", "value")]),
            PaintTile: row([lb("paint tile"), slot("TileIndex", "tile"), lb("at x"), slot("TileX", "x"), lb("y"), slot("TileY", "y"), lb("z", true), slot("TileZ", "z", { when: is3d }), lb("of map"), slot("TileMap", "map")]),
            SetParallax: row([lb("set parallax of layer"), slot("ParallaxLayer", "layer"), dd("axis", parallaxAxisOptions), lb("to"), slot("ParallaxValue", "value")]),
            SetCloudLayer: row([lb("set cloud layer"), slot("CloudLayer", "layer"), dd("property", cloudLayerOptions), lb("to"), slot("CloudLayerValue", "value")]),
            SetCloudDrift: row(vector("set cloud drift to", ["CloudDriftX","CloudDriftY","CloudDriftZ"], ["x","y","z"])),
            BurstParticles: row([lb("burst"), slot("ParticleCount", "count"), lb("particles")]),
            SetEmitterDial: row([lb("set emitter"), dd("dial", () => opts(["Rate","Lifetime","Speed","Spread","Gravity","SizeStart","SizeEnd","Max"])), lb("to"), slot("EmitterValue", "value")]),
            SetTrailEnabled: row([flagDefaultTrue("enabled", visibleOptions), lb("my trail")]),
            SetEmitterPlaying: row([flagDefaultTrue("playing", [{ value: "true", label: "start" }, { value: "false", label: "stop" }]), lb("my particles")]),
            PlayAnimation: row([lb("play animation"), slot("AnimClip", "clip"), lb("at speed"), slot("AnimSpeed", "speed")]),
            StopAnimation: row([lb("stop my animation")]),
            SetAnimationSpeed: row([lb("set animation speed to"), slot("AnimSpeed", "speed")]),
            FireAnimationTrigger: row([lb("fire animation trigger"), slot("AnimTrigger", "name")]),
            SetRigSlot: row([lb("set rig slot"), slot("RigSlot", "slot"), lb("to attachment"), slot("RigAttachment", "attachment")]),
            SetSlotTint: row([lb("tint rig slot"), slot("RigSlot", "slot"), lb("with"), slot("SlotColor", "color")]),
            SetIkTarget: row([lb("point IK"), slot("IkConstraint", "constraint"), lb("at x"), slot("IkX", "x"), lb("y"), slot("IkY", "y")]),
            SetSpriteDial: row([lb("set sprite"), dd("dial", () => opts(["FlipX","FlipY","Order","YSort","Palette","OutlineWidth","Pop","FloatNumber"])), lb("to"), slot("SpriteValue", "value")]),
            // Sound
            PlaySound: row([lb("play sound"), slot("SoundAsset", "sound"), lb("volume"), slot("SoundVolume", "volume"), lb("pitch"), slot("SoundPitch", "pitch"), flag("loop", soundLoopOptions), lb("on"), dd("bus", soundBusOptions)]),
            PlaySoundAt: row([lb("play sound"), slot("SoundAsset", "sound"), lb("volume"), slot("SoundVolume", "volume"), lb("pitch"), slot("SoundPitch", "pitch"), flag("loop", soundLoopOptions), lb("on"), dd("bus", soundBusOptions), lb("at"), slot("SoundTarget", "target")]),
            StopSound: row([lb("stop sound"), slot("SoundAsset", "sound")]),
            StopEmitterSound: row([lb("stop sound"), slot("SoundAsset", "sound"), lb("at"), slot("SoundTarget", "target")]),
            RetuneEmitterSound: row([lb("set sound"), slot("SoundAsset", "sound"), lb("volume"), slot("SoundVolume", "volume"), lb("pitch"), slot("SoundPitch", "pitch"), lb("at"), slot("SoundTarget", "target")]),
            SetScoreIntensity: row([lb("set score intensity to"), slot("SoundVolume", "intensity")]),
            SetSoundVolume: row([lb("set volume of sound"), slot("SoundAsset", "sound"), lb("to"), slot("SoundVolume", "volume")]),
            SetSoundPitch: row([lb("set pitch of sound"), slot("SoundAsset", "sound"), lb("to"), slot("SoundPitch", "pitch")]),
            SetBusVolume: row([lb("set"), dd("bus", soundBusOptions), lb("volume to"), slot("SoundVolume", "volume")]),
            SetReverb: row([lb("set reverb to"), dd("preset", reverbPresetOptions)]),
            MuffleUnderwater: row([lb("muffle"), dd("bus", soundBusOptions), lb("while underwater?"), flagDefaultTrue("enabled", onOffOptions)]),
            // Components
            SetComponentField: row([lb("set"), dd("field", componentFieldOptions, { placeholder: "field" }), lb("of"), dd("component", () => opts(customComponents().map(c => c.name)), { placeholder: "component" }), lb("to"), slot("ComponentFieldValue", "value")]),
            SetCameraView: row([lb("set my camera to"), dd("view", cameraViewOptions)]),
            SetCameraPitch: row([lb("set my camera pitch to"), slot("CameraPitchDegrees", "degrees")]),
            SetCameraFov: row([lb("set my camera fov to"), slot("CameraFovDegrees", "fov")]),
            AttachComponent: row([lb("attach"), dd("component", attachableOptions, { placeholder: "component" })]),
            DetachComponent: row([lb("detach"), dd("component", detachableOptions, { placeholder: "component" })]),
            SetParent: row([lb("attach me to"), slot("ParentTarget", "parent")]),
            // Actors
            CreateClone: row([lb("create a clone of"), dd("of", () => [{ value: "", label: "myself" }].concat(actorOptions(false)), { placeholder: "myself" })]),
            CreateActor: row([lb("create actor"), slot("NewActorName", "name"), lb("at x:"), slot("NewActorX", "x"), lb("y:"), slot("NewActorY", "y"), lb("z:", true), slot("NewActorZ", "z", { when: is3d })]),
            DeleteActor: row([lb("delete"), slot("DeleteTarget", "target")]),
            // Control
            Wait: row([lb("wait"), slot("WaitDuration", "duration"), lb("seconds")]),
            WaitUntil: row([lb("wait until"), slot("WaitUntilCondition", "condition", { bool: true })]),
            If: { head: [lb("if"), slot("Condition", "condition", { bool: true }), lb("then")], mouths: ["body"] },
            IfElse: { head: [lb("if"), slot("Condition", "condition", { bool: true }), lb("then")], mouths: ["then_body", "else_body"], separators: ["else"] },
            Repeat: { head: [lb("repeat"), slot("RepeatCount", "count")], mouths: ["body"] },
            Forever: { head: [lb("forever")], mouths: ["body"] },
            While: { head: [lb("while"), slot("Condition", "condition", { bool: true })], mouths: ["body"] },
            EscapeLoop: cap([lb("break out of the loop")]),
            ContinueLoop: cap([lb("next loop iteration")]),
            StopAll: cap([lb("stop everything")]),
            SetMouseLocked: row([flagDefaultTrue("locked", mouseLockOptions), lb("mouse")]),
            RumbleGamepad: row([lb("rumble gamepad at"), slot("RumbleStrength", "strength"), lb("for"), slot("RumbleDuration", "duration"), lb("secs")]),
            BindAction: row([lb("bind"), slot("ActionBinding", "binding"), lb("to action"), slot("ActionName", "action")]),
            ClearActionBindings: row([lb("clear bindings of action"), slot("ActionName", "action")]),
            // Interface
            ShowPanel: row([lb("show panel"), slot("UiId", "element"), slot("UiContent", "title"), flag("modal", modalOptions)].concat(placement())),
            ShowLabel: row(showRow("show label", "text")),
            ShowButton: row(showRow("show button", "label")),
            ShowImage: row(showRow("show image", "asset")),
            ShowInput: row(showRow("show text input", "placeholder")),
            ShowSlider: row(showRow("show slider", "", [lb("min"), slot("UiMin", "min"), lb("max"), slot("UiMax", "max"), lb("value"), slot("UiValue", "value")])),
            ShowToggle: row(showRow("show toggle", "label", [flag("on", onOffOptions)])),
            ShowWidget: row([lb("show"), dd("kind", () => opts(["VerticalBox", "HorizontalBox", "Grid", "Canvas", "WrapBox", "SizeBox", "Spacer", "Progress", "RadialProgress", "ListView", "Tabs", "Select", "Scrollbar", "RichText", "Tooltip"])), slot("UiId", "element"), slot("UiContent", "text")].concat(placement())),
            ShowList: row([lb("show list"), slot("UiId", "element")].concat(placement())),
            SetUiTheme: row([lb("set ui theme"), dd("theme", uiThemeOptions)]),
            BindUi: row([lb("bind"), slot("UiTarget", "element"), lb("to"), slot("UiPropValue", "value")]),
            SetUiItems: row([lb("set items of"), slot("UiTarget", "element"), lb("to"), slot("UiPropValue", "value")]),
            ScrollUi: row([lb("scroll"), slot("UiTarget", "element"), lb("to"), slot("UiPropValue", "value")]),
            SetElementTheme: row([lb("set theme of"), slot("UiTarget", "element"), lb("to"), slot("UiPropValue", "value")]),
            SetUiProp: row([lb("set"), dd("prop", uiPropOptions), lb("of"), slot("UiTarget", "element"), lb("to"), slot("UiPropValue", "value")]),
            HideElement: row([lb("hide"), slot("UiTarget", "element")]),
            HideAllUi: row([lb("hide all ui")]),
            OpenScreen: row([lb("open screen"), slot("UiTarget", "screen")]),
            CloseScreen: row([lb("close screen"), slot("UiTarget", "screen")]),
            DeleteElement: row([lb("delete"), slot("UiTarget", "element")]),
            FocusElement: row([lb("focus"), slot("UiTarget", "element")]),
            ClearFocus: row([lb("clear focus")]),
            PauseGame: row([lb("pause game")]),
            ResumeGame: row([lb("resume game")]),
            // Variables
            SetVariable: row([lb("set"), varD(), lb("to"), slot("SetVariableValue", "value")]),
            ChangeVariable: row([lb("change"), varD(), lb("by"), slot("ChangeVariableValue", "value")]),
            SaveVariable: row([lb("save"), varD()]),
            ClearSavedVariable: row([lb("clear saved"), varD()]),
            SwitchSaveSlot: row([lb("switch save slot to"), slot("SaveSlotName", "slot")]),
            DeleteSaveSlot: row([lb("delete save slot"), slot("SaveSlotName", "slot")]),
            SetLanguage: row([lb("set language to"), slot("LanguageName", "language")]),
            // Lists
            AddToList: row([lb("add"), slot("AddToListValue", "value"), lb("to"), listD()]),
            DeleteOfList: row([lb("delete item"), slot("DeleteOfListIndex", "index"), lb("of"), listD()]),
            DeleteAllOfList: row([lb("delete all of"), listD()]),
            ShiftList: row([lb("shift"), listD(), lb("by"), slot("ShiftListAmount", "amount")]),
            InsertIntoList: row([lb("insert"), slot("InsertIntoListValue", "value"), lb("at"), slot("InsertIntoListIndex", "index"), lb("of"), listD()]),
            ReplaceItemOfList: row([lb("replace item"), slot("ReplaceItemOfListIndex", "index"), lb("of"), listD(), lb("with"), slot("ReplaceItemOfListValue", "value")]),
            ReverseList: row([lb("reverse"), listD()]),
            LoadJsonIntoList: row([lb("load JSON"), slot("LoadJsonIntoListText", "json"), lb("into"), listD()]),
            // Dicts
            SetDictValue: row([lb("set"), slot("SetDictKey", "key"), lb("of"), dictD(), lb("to"), slot("SetDictValue", "value")]),
            DeleteDictKey: row([lb("delete"), slot("DeleteDictKey", "key"), lb("of"), dictD()]),
            DeleteAllOfDict: row([lb("delete all of"), dictD()]),
            LoadJsonIntoDict: row([lb("load JSON"), slot("LoadJsonIntoDictText", "json"), lb("into"), dictD()]),
            Return: cap([lb("return"), slot("ReturnValue", "value")]),
            // One generic type for every plugin block: its row is the schema's label.
            PluginBlock: { head: pluginHead },
            WhenPlugin: header(pluginHatHead),
            // One generic type for every declared verb: its row is the verb's label.
            Verb: { head: verbHead }
        };
        for (const type in r) r[type].icon = icons[type] || "blocks";
        return r;
    }

    // ─── Plugin blocks ─────────────────────────────────────────────────────
    // What installed plugins add, from the snapshot's `plugins.blocks`:
    // [{ plugin, block: BlockSchema }]. A statement is the one generic
    // `PluginBlock` row, a hat the generic `WhenPlugin` header (its slots are
    // literal text a fired event is matched against, blank for any), and a
    // reporter the generic `PluginRead` operator whose first two args name
    // the plugin and block and the rest are its slots.
    readonly property var pluginBlocks: (appState && appState.plugins ? appState.plugins.blocks : null) || []
    readonly property string pluginSource: JSON.stringify(pluginBlocks.map(b => [b.plugin, b.block.type_id, b.block.kind, b.block.label, b.block.category, b.block.event || "", b.block.returns ? b.block.returns.type : "", b.block.slots.map(sl => [sl.name, sl.type, sl.default === undefined ? null : sl.default])]))
    onPluginSourceChanged: { pluginPieces = ({}); registerPluginEntries(); BlockRegistry.revision++; }
    // The row's pieces per block. The canvas rebuilds a row's controls when
    // the array changes, so the same objects come back until the plugins do.
    property var pluginPieces: ({})
    function pluginSchema(plugin, block) {
        for (const b of pluginBlocks) if (b.plugin === plugin && b.block.type_id === block) return b.block;
        return null;
    }
    // A label's words and slots in order: "set {actor} health to {value}".
    // `slotPiece(index, slot)` makes the piece for a slot.
    function pluginLabelPieces(schema, slotPiece) {
        const pieces = [];
        schema.label.split(/\{([^}]*)\}/).forEach((part, i) => {
            if (i % 2 === 0) {
                if (part.trim().length) pieces.push(lb(part.trim()));
                return;
            }
            const index = schema.slots.findIndex(sl => sl.name === part);
            if (index >= 0) pieces.push(slotPiece(index, schema.slots[index]));
        });
        return pieces;
    }
    function pluginHead(ins) {
        const key = ins.plugin + "/" + ins.block;
        if (pluginPieces[key]) return pluginPieces[key];
        const schema = pluginSchema(ins.plugin, ins.block);
        const pieces = schema
            ? pluginLabelPieces(schema, (index) => ({ kind: "value", field: "PluginArg:" + index, key: "args", index: index }))
            : [lb(key + " (not installed)")];
        pluginPieces[key] = pieces;
        return pieces;
    }
    function pluginHatHead(ins) {
        const key = "hat:" + ins.plugin + "/" + ins.block;
        if (pluginPieces[key]) return pluginPieces[key];
        const schema = pluginSchema(ins.plugin, ins.block);
        const pieces = schema
            ? pluginLabelPieces(schema, (index, slot) => ({ kind: "text", key: "args", index: index, placeholder: slot.name })).map(p => p.kind === "label" ? lb(p.text.toUpperCase()) : p)
            : [lb(ins.plugin + "/" + ins.block + " (not installed)")];
        pluginPieces[key] = pieces;
        return pieces;
    }
    // A reporter's words and slots; its args start after the plugin and block.
    function pluginLayout(value) {
        const args = value && value.args ? value.args : [];
        const plugin = args[0] ? args[0].value : "", block = args[1] ? args[1].value : "";
        const key = "read:" + plugin + "/" + block;
        if (pluginPieces[key]) return pluginPieces[key];
        const schema = pluginSchema(plugin, block);
        const pieces = schema
            ? pluginLabelPieces(schema, (index, slot) => ({ label: "", arg: index + 2, bool: slot.type === "bool" })).map(p => p.kind === "label" ? { label: p.text, arg: -1, bool: false } : p)
            : [{ label: plugin + "/" + block + " (not installed)", arg: -1, bool: false }];
        pluginPieces[key] = pieces;
        return pieces;
    }
    function pluginResult(value) {
        const args = value && value.args ? value.args : [];
        const schema = pluginSchema(args[0] ? args[0].value : "", args[1] ? args[1].value : "");
        const type = schema && schema.returns ? schema.returns.type : "";
        return type === "bool" ? "bool" : (type === "int" || type === "number") ? "number" : "text";
    }
    function pluginDefault(slot) {
        const d = slot.default;
        switch (slot.type) {
        case "bool": return { kind: "Bool" };
        case "int": case "number": return num(d !== undefined && d !== null ? d : (slot.min !== undefined ? slot.min : 0));
        case "choice": return txt(d !== undefined && d !== null ? d : (slot.options.length ? slot.options[0] : ""));
        default: return txt(d !== undefined && d !== null && typeof d === "string" ? d : "");
        }
    }
    // A statement or a hat as the palette and canvas hold it.
    function pluginFresh(entry) {
        const schema = entry.block;
        if (schema.kind === "hat")
            return { id: uuid(), type: "WhenPlugin", plugin: entry.plugin, block: schema.type_id, event: schema.event || "", args: schema.slots.map(sl => sl.default === undefined || sl.default === null ? "" : String(sl.default)) };
        return { id: uuid(), type: "PluginBlock", plugin: entry.plugin, block: schema.type_id, args: schema.slots.map(pluginDefault) };
    }
    // A reporter as a value.
    function pluginValue(entry) {
        return { kind: "Op", op: "PluginRead", args: [txt(entry.plugin), txt(entry.block.type_id)].concat(entry.block.slots.map(pluginDefault)), saved: num(0) };
    }
    function pluginIsBool(entry) { return !!entry.block.returns && entry.block.returns.type === "bool"; }
    // The palette's sections, one per category the plugins name: the blocks
    // (statements and hats) and the reporters of each.
    readonly property var pluginGroups: {
        const groups = [];
        for (const entry of pluginBlocks) {
            let g = groups.find(x => x.label === entry.block.category);
            if (!g) { g = { label: entry.block.category, entries: [], reporters: [] }; groups.push(g); }
            (entry.block.kind === "reporter" ? g.reporters : g.entries).push(entry);
        }
        return groups;
    }

    // ─── Declared verbs ────────────────────────────────────────────────────
    // `builtinVerbs` (generated below from blockloom-core's verbs.rs) is in
    // plugin block schema shape, so verbs reuse the plugin row builders. A
    // statement is the one generic `Verb` row; a reporter the `Verb`
    // operator whose first arg names the verb and the rest are its slots.
    readonly property string verbStatementPrefix: "Verb:"
    readonly property string verbReadPrefix: "VerbRead:"
    property var verbPieces: ({})
    function verbSchema(name) {
        for (const v of builtinVerbs) if (v.type_id === name) return v;
        return null;
    }
    function verbHead(ins) {
        const key = ins.verb;
        if (verbPieces[key]) return verbPieces[key];
        const schema = verbSchema(key);
        const pieces = schema
            ? pluginLabelPieces(schema, (index) => ({ kind: "value", field: "PluginArg:" + index, key: "args", index: index }))
            : [lb(key + " (unknown block)")];
        verbPieces[key] = pieces;
        return pieces;
    }
    function verbLayout(value) {
        const args = value && value.args ? value.args : [];
        const name = args[0] ? args[0].value : "";
        const key = "read:" + name;
        if (verbPieces[key]) return verbPieces[key];
        const schema = verbSchema(name);
        const pieces = schema
            ? pluginLabelPieces(schema, (index, slot) => ({ label: "", arg: index + 1, bool: slot.type === "bool" })).map(p => p.kind === "label" ? { label: p.text, arg: -1, bool: false } : p)
            : [{ label: name + " (unknown reporter)", arg: -1, bool: false }];
        verbPieces[key] = pieces;
        return pieces;
    }
    function verbResult(value) {
        const args = value && value.args ? value.args : [];
        const schema = verbSchema(args[0] ? args[0].value : "");
        const type = schema && schema.returns ? schema.returns.type : "";
        return type === "bool" ? "bool" : type === "number" ? "number" : "text";
    }
    function verbFresh(schema) {
        return { id: uuid(), type: "Verb", verb: schema.type_id, args: schema.slots.map(pluginDefault) };
    }
    function verbValue(schema) {
        return { kind: "Op", op: "Verb", args: [txt(schema.type_id)].concat(schema.slots.map(pluginDefault)), saved: num(0) };
    }
    // The palette names each verb under a stand-in, filed into the section
    // its declaration names (made at the end of its category if missing).
    function verbPaletteName(schema) {
        return (schema.kind === "reporter" ? verbReadPrefix : verbStatementPrefix) + schema.type_id;
    }
    function withVerbs(sections) {
        const out = sections.map(section => Object.assign({}, section, { items: section.items.slice() }));
        for (const v of builtinVerbs) {
            let section = out.find(x => x.category === v.category && x.title === v.section);
            if (!section) {
                section = { category: v.category, title: v.section, items: [] };
                let at = -1;
                out.forEach((x, i) => { if (x.category === v.category) at = i; });
                out.splice(at < 0 ? out.length : at + 1, 0, section);
            }
            section.items.push(verbPaletteName(v));
        }
        return out;
    }
    readonly property var verbOperators: builtinVerbs.filter(v => v.kind === "reporter").map(v => {
        const value = verbValue(v);
        return [verbPaletteName(v), verbResult(value), value.args.length, value.args];
    })
    function registerVerbEntries() {
        const rows = {}, prefabs = {}, ops = {};
        for (const v of builtinVerbs) {
            const schema = v;
            if (schema.kind === "reporter") {
                ops[verbPaletteName(schema)] = { layout: verbLayout, result: verbResult };
            } else {
                rows[verbPaletteName(schema)] = { head: verbHead, icon: schema.icon || "blocks" };
                prefabs[verbPaletteName(schema)] = () => verbFresh(schema);
            }
        }
        BlockRegistry.registerRows(rows);
        BlockRegistry.registerPrefabs(prefabs);
        BlockRegistry.registerOperators(ops);
    }

    // ─── Fresh palette blocks (paletteState.ts) ────────────────────────────
    function num(v) { return { kind: "Number", value: v }; }
    function txt(v) { return { kind: "Text", value: v }; }
    function uiPlacement(anchor) { return { anchor: anchor, x: num(0), y: num(0), width: num(0), height: num(0), parent: txt("") }; }
    function defaults(type) {
        const blank = { kind: "Bool" };
        switch (type) {
        case "WhenKeyPressed": return { key: "space" };
        case "WhenActionPressed": return { action: "Jump" };
        case "WhenCollision": return { with: "", phase: "Enter", scope: "Any" };
        case "WhenMessage": case "Broadcast": return { name: "message1" };
        case "WhenTestRuns": return { name: "my test" };
        case "WhenPlayerJoins": case "WhenPlayerLeaves": return { player: "" };
        case "BlockHeader": return { block_id: "" };
        case "Move": return { steps: num(10) };
        case "GoTo": return { x: num(0), y: num(0), z: num(0) };
        case "NavigateTo": return { x: num(0), y: num(0), z: num(0), speed: num(4) };
        case "ChangePosition": return { axis: "X", by: num(10) };
        case "Glide": return { seconds: num(1), x: num(0), y: num(0), z: num(0), easing: "Linear" };
        case "TweenScale": return { factor: num(1), seconds: num(1), easing: "Linear" };
        case "TweenRotation": return { axis: "Z", degrees: num(90), seconds: num(1), easing: "EaseOut" };
        case "TweenColor": return { color: txt("#FFAB19"), seconds: num(1), easing: "EaseOut" };
        case "PlayAnimation": return { clip: txt("walk"), speed: num(1) };
        case "SetAnimationSpeed": return { speed: num(1) };
        case "WhenAnimationEnds": return { clip: "" };
        case "WhenAnimationMarker": return { marker: "" };
        case "WhenEnterRoom": return { room: "" };
        case "FireAnimationTrigger": return { name: txt("jump") };
        case "SetRigSlot": return { slot: txt("hand"), attachment: txt("fist") };
        case "SetSlotTint": return { slot: txt("cape"), color: txt("#FF4C4C") };
        case "SetIkTarget": return { constraint: txt("reach"), x: num(40), y: num(0) };
        case "SetSpriteDial": return { dial: "FlipX", value: num(1) };
        case "Turn": return { axis: "Z", degrees: num(15) };
        case "SetRotation": return { axis: "Z", degrees: num(0) };
        case "PointTowards": return { target: "mouse" };
        case "SetScale": return { factor: num(1) };
        case "SetBody": return { body: "Dynamic" };
        case "ApplyImpulse": return { x: num(0), y: num(5), z: num(0) };
        case "AddForce": return { mode: "Force", x: num(0), y: num(10), z: num(0) };
        case "MotorAct": return { action: "Intent", x: num(0), y: num(0), z: num(0) };
        case "JointAct": return { action: "MotorSpeed", joint: "1", value: num(90) };
        case "SetMotor": return { property: "WalkSpeed", value: num(5) };
        case "ControllerMove": return { mode: "Simple", x: num(0), y: num(0), z: num(0) };
        case "SetController": return { property: "Radius", value: num(0.5) };
        case "AddTorque": return { mode: "Force", x: num(0), y: num(0), z: num(1) };
        case "CastRay": return { hits: "Nearest", triggers: "UseGlobal", from_x: num(0), from_y: num(0), from_z: num(0), to_x: num(0), to_y: num(-10), to_z: num(0) };
        case "CastBall": return { triggers: "UseGlobal", radius: num(0.5), from_x: num(0), from_y: num(0), from_z: num(0), to_x: num(0), to_y: num(-10), to_z: num(0) };
        case "OverlapBall": return { triggers: "UseGlobal", radius: num(1), x: num(0), y: num(0), z: num(0) };
        case "FindClosest": return { triggers: "UseGlobal", range: num(10), x: num(0), y: num(0), z: num(0) };
        case "SetVelocity": return { x: num(0), y: num(0), z: num(0) };
        case "SetGravity": return { x: num(0), y: num(-9.81), z: num(0) };
        case "SetDensity": return { density: num(1) };
        case "SetMass": return { mass: num(1) };
        case "SetTrigger": return { trigger: false };
        case "SetCollisionLayer": return { layer: num(1) };
        case "SetCollisionMask": return { mask: num(255) };
        case "Say": return { text: txt("Hello!") };
        case "SetVisible": return { visible: true };
        case "SetColor": return { color: txt("#FFAB19") };
        case "SetLook2d": return { dial: "AmbientLight", value: txt("0.5") };
        case "SetRenderSetting": return { setting: "Quality", value: txt("High") };
        case "SetExposure": return { ev: num(9.7) };
        case "SetLightIntensity": return { intensity: num(800) };
        case "SetEmissiveStrength": return { strength: num(2) };
        case "SetHdrOutput": return { enabled: true };
        case "SetPeakBrightness": return { nits: num(1000) };
        case "EnableVolume": return { enabled: true, volume: txt("") };
        case "SetVolumeWeight": return { volume: txt(""), weight: num(1) };
        case "CaptureProbes": return {};
        case "SetShadowDistance": return { distance: num(50) };
        case "SetLightShadows": return { enabled: true };
        case "SetRayTracing": return { enabled: true };
        case "SetGiBounces": return { bounces: num(3) };
        case "SetGiSamples": return { samples: num(8) };
        case "SetFogDensity": return { density: num(0.01) };
        case "SetAurora": return { kp: num(5) };
        case "StrikeLightning": return { x: num(0), y: num(0), z: num(0) };
        case "Fracture": return { target: txt("myself") };
        case "Splash": return { x:num(0),y:num(0),z:num(0),radius:num(1),strength:num(0.2) };
        case "PuffSmoke": return { x:num(0),y:num(0),z:num(0),radius:num(2),strength:num(1) };
        case "SpawnDecal": return { preset: "Blood", x: num(0), y: num(0), z: num(0), nx: num(0), ny: num(1), nz: num(0), size: num(1), lifetime: num(20), fade: num(3) };
        case "FadeDecals": return { x: num(0), y: num(0), z: num(0), radius: num(5), seconds: num(1) };
        case "SetLightningRate": return { rate: num(6) };
        case "SetWind": return { property: "Speed", value: num(5) };
        case "SetClouds": return { property: "Coverage", value: num(0.5) };
        case "WhenWeather": return { weather: "" };
        case "WhenSprouts": return { actor: "" };
        case "SetTimeOfDay": return { time: num(12) };
        case "AdvanceTime": return { hours: num(1) };
        case "SetPrecipitation": return { property: "Rain", value: num(0.5) };
        case "BlendWeather": return { weather: txt("Storm"), seconds: num(5) };
        case "SetWater": return { property: "Level", value: num(0) };
        case "SetMoisture": return { actor: txt(""), value: num(1) };
        case "PaintTile": return { map: txt(""), tile: num(0), x: num(0), y: num(0), z: num(0) };
        case "SetParallax": return { layer: txt("Background"), axis: "Both", value: num(0.5) };
        case "SetCloudLayer": return { layer: num(1), property: "Coverage", value: num(0.5) };
        case "SetCloudDrift": return { x: num(0), y: num(0), z: num(0) };
        case "BurstParticles": return { count: num(24) };
        case "SetEmitterDial": return { dial: "Rate", value: num(24) };
        case "SetTrailEnabled": return { enabled: true };
        case "SetEmitterPlaying": return { playing: true };
        case "WhenMotor": return { event: "Land" };
        case "WhenGrabbed": return { phase: "Grabbed" };
        case "WhenParticles": return { event: "Spawn" };
        case "SwitchScene": return { scene: txt("Scene 2"), transition: txt("none") };
        case "PlayCutscene": return { cutscene: txt("Opener") };
        case "CameraShake": return { amount: num(0.5) };
        case "SetTimeScale": return { scale: num(0.5) };
        case "Hitstop": return { frames: num(6) };
        case "SetLetterbox": return { on: num(1) };
        case "FadeScreen": return { color: txt("black") };
        case "WhenCutsceneSignal": return { signal: "" };
        case "PlaySound": return { sound: txt("assets/sounds/sound.wav"), volume: num(100), pitch: num(1), loop: false, bus: "Sfx" };
        case "PlaySoundAt": return { sound: txt("assets/sounds/sound.wav"), volume: num(100), pitch: num(1), loop: false, bus: "Sfx", target: txt("") };
        case "StopSound": return { sound: txt("") };
        case "StopEmitterSound": return { sound: txt(""), target: txt("") };
        case "RetuneEmitterSound": return { sound: txt(""), volume: num(100), pitch: num(1), target: txt("") };
        case "SetScoreIntensity": return { intensity: num(100) };
        case "SetSoundVolume": return { sound: txt(""), volume: num(100) };
        case "SetSoundPitch": return { sound: txt(""), pitch: num(1) };
        case "SetBusVolume": return { bus: "Sfx", volume: num(100) };
        case "SetReverb": return { preset: "Cave" };
        case "MuffleUnderwater": return { bus: "Sfx", enabled: true };
        case "SetComponentField": return { component: "", field: "", value: num(0) };
        case "SetCameraView": return { view: "ThirdPerson" };
        case "SetCameraPitch": return { degrees: num(0) };
        case "SetCameraFov": return { fov: num(75) };
        case "AttachComponent": case "DetachComponent": return { component: "" };
        case "SetParent": return { parent: txt("") };
        case "CreateClone": return { of: "" };
        case "CreateActor": return { name: txt("Actor"), x: num(0), y: num(0), z: num(0) };
        case "DeleteActor": return { target: txt("myself") };
        case "Wait": return { duration: num(1) };
        case "WaitUntil": return { condition: blank };
        case "If": return { condition: blank, body: [] };
        case "IfElse": return { condition: blank, then_body: [], else_body: [] };
        case "Repeat": return { count: num(10), body: [] };
        case "Forever": return { body: [] };
        case "While": return { condition: blank, body: [] };
        case "SetVariable": return { name: firstName(0), value: num(0) };
        case "ChangeVariable": return { name: firstName(0), value: num(1) };
        case "CallBlock": return { block_id: "", args: [] };
        case "BranchCallBlock": return { block_id: "", args: [], branches: [] };
        case "RunBranch": return { name: "" };
        case "PluginBlock": return { plugin: "", block: "", args: [] };
        case "Verb": return { verb: "", args: [] };
        case "WhenPlugin": return { plugin: "", block: "", event: "", args: [] };
        case "Return": return { value: num(0) };
        case "SetMouseLocked": return { locked: true };
        case "RumbleGamepad": return { strength: num(100), duration: num(0.5) };
        case "BindAction": return { action: txt("Jump"), binding: txt("space") };
        case "ClearActionBindings": return { action: txt("Jump") };
        case "WhenUiEvent": return { element: "my-button", event: "hover" };
        case "WhenUiClicked": case "WhenUiChanged": return { element: "my-button" };
        case "ShowPanel": return Object.assign(uiPlacement("Center"), { element: txt("menu"), title: txt("Menu"), modal: true });
        case "ShowLabel": return Object.assign(uiPlacement("TopLeft"), { element: txt("score"), text: txt("Score: 0") });
        case "ShowButton": return Object.assign(uiPlacement("Center"), { element: txt("resume"), label: txt("Resume") });
        case "ShowImage": return Object.assign(uiPlacement("TopLeft"), { element: txt("logo"), asset: txt("") });
        case "ShowInput": return Object.assign(uiPlacement("Center"), { element: txt("name"), placeholder: txt("your name") });
        case "ShowSlider": return Object.assign(uiPlacement("Center"), { element: txt("volume"), min: num(0), max: num(100), value: num(50) });
        case "ShowToggle": return Object.assign(uiPlacement("Center"), { element: txt("shadows"), label: txt("Shadows"), on: true });
        case "ShowWidget": return Object.assign(uiPlacement("TopLeft"), { kind: "VerticalBox", element: txt("widget"), text: txt("") });
        case "ShowList": return Object.assign(uiPlacement("Center"), { element: txt("items"), width: num(280), height: num(240) });
        case "SetUiTheme": return { theme: "Dark" };
        case "BindUi": return { element: txt("widget"), value: txt("[]") };
        case "SetUiItems": return { element: txt("widget"), value: txt("[]") };
        case "ScrollUi": return { element: txt("widget"), value: txt("0") };
        case "SetElementTheme": return { element: txt("widget"), value: txt("Dark") };
        case "SetUiProp": return { prop: "Text", element: txt("score"), value: txt("") };
        case "SaveVariable": case "ClearSavedVariable": return { name: firstName(0) };
        case "SwitchSaveSlot": case "DeleteSaveSlot": return { slot: txt("slot 1") };
        case "SetLanguage": return { language: txt("en") };
        case "AddToList": return { name: firstName(1), value: num(0) };
        case "DeleteOfList": return { name: firstName(1), index: num(1) };
        case "DeleteAllOfList": case "ReverseList": return { name: firstName(1) };
        case "ShiftList": return { name: firstName(1), amount: num(1) };
        case "InsertIntoList": return { name: firstName(1), value: num(0), index: num(1) };
        case "ReplaceItemOfList": return { name: firstName(1), index: num(1), value: num(0) };
        case "LoadJsonIntoList": return { name: firstName(1), json: txt("") };
        case "SetDictValue": return { name: firstName(2), key: txt(""), value: num(0) };
        case "DeleteDictKey": return { name: firstName(2), key: txt("") };
        case "DeleteAllOfDict": return { name: firstName(2) };
        case "LoadJsonIntoDict": return { name: firstName(2), json: txt("") };
        case "HideElement": case "DeleteElement": return { element: txt("menu") };
        case "FocusElement": return { element: txt("name") };
        case "OpenScreen": case "CloseScreen": return { screen: txt("Pause") };
        default: return {};
        }
    }
    function uuid() { return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, c => { const r = Math.random() * 16 | 0; return (c === "x" ? r : (r & 3 | 8)).toString(16); }); }
    // A fresh block of `type`, with the defaults that make it useful straight away.
    function fresh(type) { return Object.assign({ id: uuid(), type: type }, defaults(type)); }

    // ─── Sensing reporters, registered in blockloom-core/src/value.rs ───────
    readonly property var sensing: ({
        KeyDown: { prefix: "key", suffix: "down?", result: "bool", enumArg: { index: 0, options: keyOptions } },
        MouseDown: { prefix: "mouse down?", result: "bool" },
        MouseButtonDown: { prefix: "mouse button", suffix: "down?", result: "bool", enumArg: { index: 0, options: mouseButtonOptions } },
        MouseX: { prefix: "mouse x", result: "number" },
        MouseY: { prefix: "mouse y", result: "number" },
        MouseDeltaX: { prefix: "mouse delta x", result: "number" },
        MouseDeltaY: { prefix: "mouse delta y", result: "number" },
        MouseLocked: { prefix: "mouse locked?", result: "bool" },
        Timer: { prefix: "timer", result: "number" },
        UiValue: { prefix: "value of", result: "number" },
        UiText: { prefix: "text of", result: "text" },
        UiSelectedIndex: { prefix: "selected index of", result: "number" },
        UiShown: { prefix: "is", suffix: "shown?", result: "bool" },
        UiExists: { prefix: "does", suffix: "exist?", result: "bool" },
        UiFocus: { prefix: "focused element", result: "text" },
        GamePaused: { prefix: "game paused?", result: "bool" },
        MyPosition: { prefix: "my", suffix: "position", result: "number", enumArg: { index: 0, options: axisOptions } },
        CameraPosition: { prefix: "camera", suffix: "position", result: "number", enumArg: { index: 0, options: axisOptions } },
        CameraDirection: { prefix: "camera", suffix: "direction", result: "number", enumArg: { index: 0, options: axisOptions } },
        MyRotation: { prefix: "my", suffix: "rotation", result: "number", enumArg: { index: 0, options: axisOptions } },
        MyLocalPosition: { prefix: "my local", suffix: "position", result: "number", enumArg: { index: 0, options: axisOptions } },
        Touching: { prefix: "touching", result: "bool" },
        ActionDown: { prefix: "action", suffix: "down?", result: "bool" },
        ActionPressed: { prefix: "action", suffix: "pressed?", result: "bool" },
        ActionReleased: { prefix: "action", suffix: "released?", result: "bool" },
        ActionValue: { prefix: "action value", result: "number" },
        TouchCount: { prefix: "touch count", result: "number" },
        TouchX: { prefix: "touch", suffix: "x", result: "number" },
        TouchY: { prefix: "touch", suffix: "y", result: "number" },
        GamepadConnected: { prefix: "gamepad connected?", result: "bool" },
        PlayerCount: { prefix: "player count", result: "number" },
        PlayerConnected: { prefix: "player", suffix: "connected?", result: "bool" },
        PlayerKeyDown: { prefix: "player", suffix: "down?", result: "bool", enumArg: { index: 1, options: playerKeyOptions } },
        GamepadAxis: { prefix: "gamepad axis", result: "number", enumArg: { index: 0, options: gamepadAxisOptions } },
        GamepadButtonDown: { prefix: "gamepad button", suffix: "down?", result: "bool", enumArg: { index: 0, options: gamepadButtonOptions } },
        IsTrigger: { prefix: "is", suffix: "a trigger?", result: "bool" },
        CollisionLayer: { prefix: "collision layer of", result: "number" },
        RayHit: { prefix: "ray from", suffix: "hits", result: "text" },
        QueryNumber: { prefix: "hit", infix: "'s", result: "number", enumArg: { index: 1, options: hitNumberOptions } },
        ControllerNumber: { prefix: "controller", infix: "'s", result: "number", enumArg: { index: 1, options: controllerNumberOptions } },
        MotorNumber: { prefix: "motor", result: "number", enumArg: { index: 0, options: motorNumberOptions } },
        JointNumber: { prefix: "joint", result: "number", enumArg: { index: 0, options: jointNumberOptions } },
        MotorText: { prefix: "motor", result: "text", enumArg: { index: 0, options: motorTextOptions } },
        ControllerText: { prefix: "controller", infix: "'s", result: "text", enumArg: { index: 1, options: controllerTextOptions } },
        QueryText: { prefix: "hit", infix: "'s", result: "text", enumArg: { index: 1, options: hitTextOptions } },
        RayDistance: { prefix: "ray distance from", result: "number" },
        CircleHit: { prefix: "ball at", suffix: "overlaps", result: "text" },
        DistanceTo: { prefix: "distance to", result: "number" },
        ComponentField: { prefix: "my", infix: "field", result: "number" },
        IsClone: { prefix: "am I a clone?", result: "bool" },
        MyParent: { prefix: "the actor I hang off", result: "text" },
        NewActor: { prefix: "the actor I made", result: "text" },
        ActorCount: { prefix: "how many", suffix: "there are", result: "number" },
        ActorPosition: { infix: "'s", suffix: "position", result: "number", enumArg: { index: 1, options: axisOptions } },
        ActorLocalPosition: { infix: "'s local", suffix: "position", result: "number", enumArg: { index: 1, options: axisOptions } },
        Velocity: { infix: "'s", suffix: "velocity", result: "number", enumArg: { index: 1, options: axisOptions } },
        AngularVelocity: { infix: "'s", suffix: "angular velocity", result: "number", enumArg: { index: 1, options: axisOptions } },
        Mass: { prefix: "mass of", result: "number" },
        IsGrounded: { prefix: "is", suffix: "grounded?", result: "bool" },
        SoundPlaying: { prefix: "is", suffix: "playing?", result: "bool" },
        BusVolume: { prefix: "volume of", suffix: "bus", result: "number", enumArg: { index: 0, options: soundBusOptions } },
        IsTweening: { prefix: "tweening?", result: "bool" },
        CurrentClip: { prefix: "current clip", result: "text" },
        CurrentFrame: { prefix: "current frame", result: "number" },
        AnimationPlaying: { prefix: "animation playing?", result: "bool" },
        Atmosphere: { prefix: "air", result: "number", enumArg: { index: 0, options: atmosphereOptions } },
        FrameTime: { prefix: "frame time", result: "number" },
        DrawCalls: { prefix: "estimated mesh draws", result: "number" },
        CurrentQuality: { prefix: "current quality", result: "text" },
        DlssAvailable: { prefix: "DLSS available?", result: "bool" },
        SceneLuminance: { prefix: "scene luminance", result: "number" },
        IsHdrDisplay: { prefix: "HDR display?", result: "bool" },
        PeakBrightness: { prefix: "peak brightness", result: "number" },
        ActiveVolumes: { prefix: "active volumes", result: "text" },
        CurrentScene: { prefix: "current scene", result: "text" },
        SceneNames: { prefix: "scene names", result: "text" },
        SaveSlot: { prefix: "save slot", result: "text" },
        SaveSlots: { prefix: "save slots", result: "text" },
        Language: { prefix: "language", result: "text" },
        LocalizedText: { prefix: "text for", result: "text" },
        IsCutscenePlaying: { prefix: "is cutscene playing?", result: "bool" },
        CutsceneTime: { prefix: "cutscene time", result: "number" },
        TimeOfDay: { prefix: "time of day", result: "number" },
        SunElevation: { prefix: "sun elevation", result: "number" },
        CurrentWeather: { prefix: "current weather", result: "text" },
        CastsShadows: { prefix: "does", suffix: "cast shadows?", result: "bool" },
        IsRayTracing: { prefix: "ray tracing on?", result: "bool" },
        RayTracingAvailable: { prefix: "ray tracing available?", result: "bool" },
        WaterHeight: { prefix: "water height at", result: "number" },
        LightLevel: { prefix: "light level at", result: "number" },
        IsNight: { prefix: "is night?", result: "bool" },
        CameraZoom: { prefix: "camera zoom", result: "number" },
        CameraAtBounds: { prefix: "is camera at bounds?", result: "bool" },
        IsScreenShaking: { prefix: "is screen shaking?", result: "bool" },
        ScreenCover: { prefix: "screen cover", result: "number" },
        Underwater: { prefix: "is", suffix: "underwater?", result: "bool" },
        MoistureOf: { prefix: "moisture of", result: "number" },
        HasSprouted: { prefix: "has", suffix: "sprouted?", result: "bool" },
        TileAt: { prefix: "tile at", suffix: "of map", result: "number" },
        RoomContaining: { prefix: "room containing", result: "text" },
        ParticleCount: { prefix: "my particle count", result: "number" },
        ParticleEventCount: { prefix: "how many of my particles", result: "number", enumArg: { index: 0, options: particleEventOptions } },
        // The axis is typed (x, y or z); only one slot of a reporter can be a dropdown.
        ParticleEventPosition: { prefix: "where my particles last", infix: "on axis", result: "number", enumArg: { index: 0, options: particleEventOptions } }
    })
    // Blockloom's reporters as blockstitch-core describes them (arity, slot
    // types, defaults), for BlockRegistry.freshValue.
    // BEGIN GENERATED operator descriptors (blockloom-core tests/operator_descriptors.rs; BLESS=1 rewrites)
    readonly property var hostDescriptors: [
        {"kind":"KeyDown","op":"KeyDown","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"space"}}],"host":true},
        {"kind":"MouseX","op":"MouseX","arity":0,"args":[],"host":true},
        {"kind":"MouseY","op":"MouseY","arity":0,"args":[],"host":true},
        {"kind":"MouseDeltaX","op":"MouseDeltaX","arity":0,"args":[],"host":true},
        {"kind":"MouseDeltaY","op":"MouseDeltaY","arity":0,"args":[],"host":true},
        {"kind":"MouseDown","op":"MouseDown","arity":0,"args":[],"host":true},
        {"kind":"MouseLocked","op":"MouseLocked","arity":0,"args":[],"host":true},
        {"kind":"MouseButtonDown","op":"MouseButtonDown","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"left"}}],"host":true},
        {"kind":"ActionDown","op":"ActionDown","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"Jump"}}],"host":true},
        {"kind":"ActionPressed","op":"ActionPressed","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"Jump"}}],"host":true},
        {"kind":"ActionReleased","op":"ActionReleased","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"Jump"}}],"host":true},
        {"kind":"ActionValue","op":"ActionValue","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"Left"}}],"host":true},
        {"kind":"TouchCount","op":"TouchCount","arity":0,"args":[],"host":true},
        {"kind":"TouchX","op":"TouchX","arity":1,"args":[{"type":"number","default":{"kind":"Number","value":1.0}}],"host":true},
        {"kind":"TouchY","op":"TouchY","arity":1,"args":[{"type":"number","default":{"kind":"Number","value":1.0}}],"host":true},
        {"kind":"GamepadConnected","op":"GamepadConnected","arity":0,"args":[],"host":true},
        {"kind":"PlayerCount","op":"PlayerCount","arity":0,"args":[],"host":true},
        {"kind":"PlayerConnected","op":"PlayerConnected","arity":1,"args":[{"type":"number","default":{"kind":"Number","value":2.0}}],"host":true},
        {"kind":"PlayerKeyDown","op":"PlayerKeyDown","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":2.0}},{"type":"text","default":{"kind":"Text","value":"right arrow"}}],"host":true},
        {"kind":"GamepadAxis","op":"GamepadAxis","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"LeftStickX"}}],"host":true},
        {"kind":"GamepadButtonDown","op":"GamepadButtonDown","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"South"}}],"host":true},
        {"kind":"IsTweening","op":"IsTweening","arity":0,"args":[],"host":true},
        {"kind":"CurrentClip","op":"CurrentClip","arity":0,"args":[],"host":true},
        {"kind":"CurrentFrame","op":"CurrentFrame","arity":0,"args":[],"host":true},
        {"kind":"AnimationPlaying","op":"AnimationPlaying","arity":0,"args":[],"host":true},
        {"kind":"ParticleCount","op":"ParticleCount","arity":0,"args":[],"host":true},
        {"kind":"ParticleEventCount","op":"ParticleEventCount","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"Spawn"}}],"host":true},
        {"kind":"ParticleEventPosition","op":"ParticleEventPosition","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":"Spawn"}},{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"Timer","op":"Timer","arity":0,"args":[],"host":true},
        {"kind":"GamePaused","op":"GamePaused","arity":0,"args":[],"host":true},
        {"kind":"UiSelectedIndex","op":"UiSelectedIndex","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"UiValue","op":"UiValue","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"UiText","op":"UiText","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"UiShown","op":"UiShown","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"UiExists","op":"UiExists","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"UiFocus","op":"UiFocus","arity":0,"args":[],"host":true},
        {"kind":"MyPosition","op":"MyPosition","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"MyRotation","op":"MyRotation","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"MyLocalPosition","op":"MyLocalPosition","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"CameraPosition","op":"CameraPosition","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"CameraDirection","op":"CameraDirection","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"Touching","op":"Touching","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"DistanceTo","op":"DistanceTo","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"ComponentField","op":"ComponentField","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":""}},{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"IsClone","op":"IsClone","arity":0,"args":[],"host":true},
        {"kind":"MyParent","op":"MyParent","arity":0,"args":[],"host":true},
        {"kind":"NewActor","op":"NewActor","arity":0,"args":[],"host":true},
        {"kind":"ActorCount","op":"ActorCount","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"ActorPosition","op":"ActorPosition","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":""}},{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"ActorLocalPosition","op":"ActorLocalPosition","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":""}},{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"Velocity","op":"Velocity","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":""}},{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"AngularVelocity","op":"AngularVelocity","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":""}},{"type":"text","default":{"kind":"Text","value":"X"}}],"host":true},
        {"kind":"Mass","op":"Mass","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"IsGrounded","op":"IsGrounded","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"SoundPlaying","op":"SoundPlaying","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"BusVolume","op":"BusVolume","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"Master"}}],"host":true},
        {"kind":"QueryNumber","op":"QueryNumber","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":1.0}},{"type":"text","default":{"kind":"Text","value":"count"}}],"host":true},
        {"kind":"QueryText","op":"QueryText","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":1.0}},{"type":"text","default":{"kind":"Text","value":"actor"}}],"host":true},
        {"kind":"ControllerNumber","op":"ControllerNumber","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":1.0}},{"type":"text","default":{"kind":"Text","value":"grounded"}}],"host":true},
        {"kind":"ControllerText","op":"ControllerText","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":1.0}},{"type":"text","default":{"kind":"Text","value":"actor"}}],"host":true},
        {"kind":"JointNumber","op":"JointNumber","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":"angle"}},{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"MotorNumber","op":"MotorNumber","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"grounded"}}],"host":true},
        {"kind":"MotorText","op":"MotorText","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"state"}}],"host":true},
        {"kind":"Atmosphere","op":"Atmosphere","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"sun x"}}],"host":true},
        {"kind":"PluginRead","op":"PluginRead","arity":2,"args":[{"type":"text","default":{"kind":"Text","value":""}},{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"Verb","op":"Verb","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"property"}}],"host":true},
        {"kind":"FrameTime","op":"FrameTime","arity":0,"args":[],"host":true},
        {"kind":"DrawCalls","op":"DrawCalls","arity":0,"args":[],"host":true},
        {"kind":"CurrentQuality","op":"CurrentQuality","arity":0,"args":[],"host":true},
        {"kind":"DlssAvailable","op":"DlssAvailable","arity":0,"args":[],"host":true},
        {"kind":"SceneLuminance","op":"SceneLuminance","arity":0,"args":[],"host":true},
        {"kind":"IsHdrDisplay","op":"IsHdrDisplay","arity":0,"args":[],"host":true},
        {"kind":"PeakBrightness","op":"PeakBrightness","arity":0,"args":[],"host":true},
        {"kind":"IsRayTracing","op":"IsRayTracing","arity":0,"args":[],"host":true},
        {"kind":"RayTracingAvailable","op":"RayTracingAvailable","arity":0,"args":[],"host":true},
        {"kind":"ActiveVolumes","op":"ActiveVolumes","arity":0,"args":[],"host":true},
        {"kind":"LightLevel","op":"LightLevel","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}}],"host":true},
        {"kind":"CameraZoom","op":"CameraZoom","arity":0,"args":[],"host":true},
        {"kind":"CameraAtBounds","op":"CameraAtBounds","arity":0,"args":[],"host":true},
        {"kind":"IsScreenShaking","op":"IsScreenShaking","arity":0,"args":[],"host":true},
        {"kind":"ScreenCover","op":"ScreenCover","arity":0,"args":[],"host":true},
        {"kind":"IsNight","op":"IsNight","arity":0,"args":[],"host":true},
        {"kind":"WaterHeight","op":"WaterHeight","arity":2,"args":[{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}}],"host":true},
        {"kind":"Underwater","op":"Underwater","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"MoistureOf","op":"MoistureOf","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"HasSprouted","op":"HasSprouted","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"TileAt","op":"TileAt","arity":4,"args":[{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"RoomContaining","op":"RoomContaining","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"IsTrigger","op":"IsTrigger","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"CastsShadows","op":"CastsShadows","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"CollisionLayer","op":"CollisionLayer","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":""}}],"host":true},
        {"kind":"RayHit","op":"RayHit","arity":6,"args":[{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":100.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}}],"host":true},
        {"kind":"RayDistance","op":"RayDistance","arity":6,"args":[{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":100.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}}],"host":true},
        {"kind":"CurrentScene","op":"CurrentScene","arity":0,"args":[],"host":true},
        {"kind":"TimeOfDay","op":"TimeOfDay","arity":0,"args":[],"host":true},
        {"kind":"SunElevation","op":"SunElevation","arity":0,"args":[],"host":true},
        {"kind":"CurrentWeather","op":"CurrentWeather","arity":0,"args":[],"host":true},
        {"kind":"IsCutscenePlaying","op":"IsCutscenePlaying","arity":0,"args":[],"host":true},
        {"kind":"CutsceneTime","op":"CutsceneTime","arity":0,"args":[],"host":true},
        {"kind":"SceneNames","op":"SceneNames","arity":0,"args":[],"host":true},
        {"kind":"SaveSlot","op":"SaveSlot","arity":0,"args":[],"host":true},
        {"kind":"SaveSlots","op":"SaveSlots","arity":0,"args":[],"host":true},
        {"kind":"Language","op":"Language","arity":0,"args":[],"host":true},
        {"kind":"LocalizedText","op":"LocalizedText","arity":1,"args":[{"type":"text","default":{"kind":"Text","value":"message"}}],"host":true},
        {"kind":"CircleHit","op":"CircleHit","arity":4,"args":[{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":0.0}},{"type":"number","default":{"kind":"Number","value":10.0}}],"host":true}
    ]
    // END GENERATED operator descriptors
    // BEGIN GENERATED verbs (blockloom-core tests/verbs.rs; BLESS=1 rewrites)
    readonly property var builtinVerbs: [
        {"category":"actors","icon":"sliders-horizontal","kind":"statement","label":"set {property} of {actor} to {value}","purpose":"Writes one property of a component on an actor for the rest of the run, by its registry path (Light.intensity, Look.visual.color).","section":"Components","slots":[{"default":"Light.intensity","name":"property","type":"text"},{"default":"myself","name":"actor","type":"actor"},{"default":"800","name":"value","type":"any"}],"type_id":"set_property"},
        {"category":"world","icon":"cloud","kind":"statement","label":"set surface {property} to {value}","purpose":"Sets the world's snow cover or surface wetness (0 to 1) for the rest of the run, over the director and volumes.","section":"Sky and weather","slots":[{"default":"snow","name":"property","options":["snow","wetness"],"type":"choice"},{"default":1.0,"name":"value","type":"number"}],"type_id":"set_surface"},
        {"category":"world","icon":"sun","kind":"statement","label":"set live bounce of {actor} to {on}","purpose":"Turns an irradiance probe's live bounce light on or off for the rest of the run: on, it relights itself as lights and actors move; off, it goes back to its bake.","section":"Bounce light","slots":[{"default":"myself","name":"actor","type":"actor"},{"default":true,"name":"on","type":"bool"}],"type_id":"set_bounce"},
        {"category":"world","icon":"sun","kind":"statement","label":"set bounce strength of {actor} to {strength}","purpose":"Scales the light a probe gives back for the rest of the run: 1 as captured, 0 none, 2 twice as bright.","section":"Bounce light","slots":[{"default":"myself","name":"actor","type":"actor"},{"default":1.0,"name":"strength","type":"number"}],"type_id":"set_bounce_strength"},
        {"category":"world","icon":"sun","kind":"statement","label":"set bounce quality of {actor} to {quality}","purpose":"How finely a live bounce probe sees the scene and how many rays it casts, for the rest of the run. Higher costs more time each frame.","section":"Bounce light","slots":[{"default":"myself","name":"actor","type":"actor"},{"default":"medium","name":"quality","options":["low","medium","high"],"type":"choice"}],"type_id":"set_bounce_quality"},
        {"category":"looks","icon":"layers","kind":"statement","label":"play animation {clip} on layer {layer}","purpose":"Plays a clip on one of my Animation component's bone layers over the state machine, fading in by the crossfade. A clip that plays once fades back out at its end.","section":"Animation","slots":[{"default":"wave","name":"clip","type":"text"},{"default":"upper body","name":"layer","type":"text"}],"type_id":"play_layer"},
        {"category":"looks","icon":"layers","kind":"statement","label":"stop animation layer {layer}","purpose":"Fades one of my animation layers out by the crossfade, handing its bones back to the state machine.","section":"Animation","slots":[{"default":"upper body","name":"layer","type":"text"}],"type_id":"stop_layer"},
        {"category":"looks","icon":"layers","kind":"statement","label":"set animation layer {layer} weight to {weight}","purpose":"How much of its bones one of my animation layers takes from the state machine, 0 to 1, easing there by the crossfade.","section":"Animation","slots":[{"default":"upper body","name":"layer","type":"text"},{"default":0.5,"name":"weight","type":"number"}],"type_id":"set_layer_weight"},
        {"category":"looks","icon":"eye","kind":"statement","label":"make me look at {target}","purpose":"Turns my model's eyes and head toward another actor every frame, at its head when its own Animation component names one, as far as my look limits allow, until stop looking. The eyes get there first when my Animation component names them.","section":"Animation","slots":[{"default":"Player","name":"target","type":"actor"}],"type_id":"look_at"},
        {"category":"looks","icon":"eye","kind":"statement","label":"make me look at x {x} y {y} z {z}","purpose":"Turns my model's eyes and head toward a point in the world, as far as my look limits allow, until stop looking.","section":"Animation","slots":[{"default":0.0,"name":"x","type":"number"},{"default":1.5,"name":"y","type":"number"},{"default":0.0,"name":"z","type":"number"}],"type_id":"look_at_point"},
        {"category":"looks","icon":"square","kind":"statement","label":"stop looking","purpose":"Hands my model's head and eyes back to the animation.","section":"Animation","slots":[],"type_id":"stop_looking"},
        {"category":"looks","icon":"hand","kind":"statement","label":"put {prop} in my {hand}","purpose":"Has my model carry an actor in one of the hands my Animation component names, following every move the hand makes. It sits at its Grabbable's grip point when it has one, else at its middle. It leaves whatever else held it.","section":"Animation","slots":[{"default":"Lantern","name":"prop","type":"actor"},{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"put_in_hand"},
        {"category":"looks","icon":"hand","kind":"statement","label":"hold onto {target} with my {hand}","purpose":"Keeps one of my model's hands on an actor while either of us moves: a railing, a handle, the far end of a rifle in my other hand. It takes its Grabbable's grip point when it has one, else the nearest place on it, sliding along as I pass. It doesn't move me or the actor.","section":"Animation","slots":[{"default":"Railing","name":"target","type":"actor"},{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"hold_onto"},
        {"category":"looks","icon":"hand","kind":"statement","label":"let go with my {hand}","purpose":"Hands one or both of my model's arms back to the animation. A carried actor with a dynamic body falls, keeping the hand's speed.","section":"Animation","slots":[{"default":"both hands","name":"hand","options":["left hand","right hand","both hands"],"type":"choice"}],"type_id":"let_go"},
        {"category":"looks","icon":"hand","kind":"reporter","label":"actor in my {hand}","purpose":"The id of the actor one of my model's hands carries or holds onto, or empty for none.","returns":{"type":"text"},"section":"Animation","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"in_hand"},
        {"category":"looks","icon":"ruler","kind":"reporter","label":"how far my {hand} is from its hold","purpose":"How far, in metres, my arm falls short of what that hand holds onto: 0 while it reaches or holds nothing. Let go or step closer when it grows.","returns":{"type":"number"},"section":"Animation","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"hand_gap"},
        {"category":"looks","icon":"waves","kind":"statement","label":"wag my tail at {amount}","purpose":"Sets how hard my model's tail wags, from 0 (it hangs and only trails my turns) to 1, easing into it. My Animation component's IK names the tail.","section":"Animation","slots":[{"default":1.0,"name":"amount","type":"number"}],"type_id":"wag_tail"},
        {"category":"events","icon":"circle-check","kind":"statement","label":"pass test","purpose":"Ends the running playmode test as passed. Outside a test run it does nothing.","section":"Testing","slots":[],"type_id":"pass_test"},
        {"category":"events","icon":"circle-x","kind":"statement","label":"fail test {reason}","purpose":"Ends the running playmode test as failed, giving the reason. Outside a test run it does nothing.","section":"Testing","slots":[{"default":"","name":"reason","type":"text"}],"type_id":"fail_test"},
        {"category":"events","icon":"flask-conical","kind":"statement","label":"expect {condition} else fail with {message}","purpose":"Fails the running playmode test with message when condition is false, and carries on when it is true.","section":"Testing","slots":[{"default":true,"name":"condition","type":"bool"},{"default":"","name":"message","type":"text"}],"type_id":"expect"},
        {"category":"looks","icon":"user","kind":"statement","label":"go limp","purpose":"Hands my model's ragdoll bones to physics, keeping how fast I was moving, until get up. My own body stops colliding meanwhile.","section":"Animation","slots":[],"type_id":"go_limp"},
        {"category":"looks","icon":"user","kind":"statement","label":"get up","purpose":"Ends my ragdoll where it lies: my body comes back there and the animation blends back in over the ragdoll's get up time.","section":"Animation","slots":[],"type_id":"get_up"},
        {"category":"actors","icon":"sliders-horizontal","kind":"reporter","label":"{property} of {actor}","purpose":"Reads one property of a component on an actor by its registry path, as the run has it now.","returns":{"type":"any"},"section":"Components","slots":[{"default":"Light.intensity","name":"property","type":"text"},{"default":"myself","name":"actor","type":"actor"}],"type_id":"property"},
        {"category":"interface","icon":"app-window","kind":"reporter","label":"is screen {screen} open?","purpose":"Whether a screen the scene or game lists is open, by its file name without the extension or its path.","returns":{"type":"bool"},"section":"Screens","slots":[{"default":"pause","name":"screen","type":"text"}],"type_id":"screen_open"},
        {"category":"interface","icon":"panels-top-left","kind":"statement","label":"put screen {screen} on {place} at x {x} y {y} z {z}","purpose":"Moves a screen onto a panel in a 3D world: at a world position, or that many metres from a headset player's head or hand (z -1 is a metre ahead). window puts it back flat over the game. Without a headset, head and hand screens show flat.","section":"Screens","slots":[{"default":"pause","name":"screen","type":"text"},{"default":"world","name":"place","options":["world","head","left hand","right hand","window"],"type":"choice"},{"default":0.0,"name":"x","type":"number"},{"default":1.5,"name":"y","type":"number"},{"default":0.0,"name":"z","type":"number"}],"type_id":"place_screen"},
        {"category":"interface","icon":"panels-top-left","kind":"statement","label":"put screen {screen} on actor {actor} at x {x} y {y} z {z}","purpose":"Moves a screen onto a panel that rides an actor, that many metres from its middle, moving and turning with it.","section":"Screens","slots":[{"default":"pause","name":"screen","type":"text"},{"default":"myself","name":"actor","type":"actor"},{"default":0.0,"name":"x","type":"number"},{"default":1.0,"name":"y","type":"number"},{"default":0.0,"name":"z","type":"number"}],"type_id":"attach_screen"},
        {"category":"interface","icon":"rotate","kind":"statement","label":"turn screen {screen} to x {x} y {y} z {z}","purpose":"Turns a screen that is on a panel, in degrees from what it is on. At 0 it reads from its +Z side.","section":"Screens","slots":[{"default":"pause","name":"screen","type":"text"},{"default":0.0,"name":"x","type":"number"},{"default":0.0,"name":"y","type":"number"},{"default":0.0,"name":"z","type":"number"}],"type_id":"turn_screen"},
        {"category":"interface","icon":"maximize","kind":"statement","label":"make screen {screen} {width} metres wide","purpose":"Sets how wide a screen's panel is in a 3D world. Its height follows its resolution.","section":"Screens","slots":[{"default":"pause","name":"screen","type":"text"},{"default":1.0,"name":"width","type":"number"}],"type_id":"size_screen"},
        {"category":"events","icon":"eye","kind":"reporter","label":"playing in VR?","purpose":"Whether a VR headset is showing the game.","returns":{"type":"bool"},"section":"VR","slots":[],"type_id":"vr_on"},
        {"category":"events","icon":"gauge","kind":"reporter","label":"VR {reading}","purpose":"A live reading from this headset. Refresh rate is the display speed, FPS counts game frames. Unavailable readings return zero.","returns":{"type":"number"},"section":"VR","slots":[{"default":"refresh Hz","name":"reading","options":["refresh Hz","maximum Hz","FPS","CPU ms","GPU ms","dropped frames","resolution scale"],"type":"choice"}],"type_id":"vr_performance"},
        {"category":"events","icon":"eye","kind":"reporter","label":"is VR {part} tracked?","purpose":"Whether the headset knows where the player's head or a controller is right now.","returns":{"type":"bool"},"section":"VR","slots":[{"default":"right hand","name":"part","options":["head","left hand","right hand"],"type":"choice"}],"type_id":"vr_tracked"},
        {"category":"events","icon":"move-3d","kind":"reporter","label":"{axis} of VR {part}","purpose":"Where the player's head or a controller is in the world; its last known place while it isn't tracked, and 0 without a headset.","returns":{"type":"number"},"section":"VR","slots":[{"default":"x","name":"axis","options":["x","y","z"],"type":"choice"},{"default":"right hand","name":"part","options":["head","left hand","right hand"],"type":"choice"}],"type_id":"vr_position"},
        {"category":"events","icon":"move-3d","kind":"reporter","label":"{axis} direction of VR {part}","purpose":"Which way the player's head looks or a controller points, as a direction one long.","returns":{"type":"number"},"section":"VR","slots":[{"default":"x","name":"axis","options":["x","y","z"],"type":"choice"},{"default":"right hand","name":"part","options":["head","left hand","right hand"],"type":"choice"}],"type_id":"vr_direction"},
        {"category":"events","icon":"vibrate","kind":"statement","label":"rumble VR {hand} at {strength} for {seconds} seconds","purpose":"Rumbles one VR controller at strength 0-100. Does nothing without a headset.","section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"},{"default":50.0,"name":"strength","type":"number"},{"default":0.2,"name":"seconds","type":"number"}],"type_id":"vr_rumble"},
        {"category":"events","icon":"rotate-ccw","kind":"statement","label":"turn VR player {degrees} degrees","purpose":"Turns a headset player on the spot, positive to the left. Turning in steps of 30 or so is easier on the stomach than turning smoothly.","section":"VR","slots":[{"default":30.0,"name":"degrees","type":"number"}],"type_id":"vr_turn"},
        {"category":"events","icon":"crosshair","kind":"statement","label":"recenter VR player","purpose":"Puts a headset player back at the game's camera, facing its way, wherever they have moved in their room.","section":"VR","slots":[],"type_id":"vr_recenter"},
        {"category":"events","icon":"sliders-horizontal","kind":"statement","label":"set VR player's {setting} to {value}","purpose":"Changes how the VR player stands and how their sticks move them for the rest of the run, for a comfort menu: it goes over the VR player and VR stick movement components of any scene's actor. Switches take 1 for on and 0 for off; angles are degrees, lengths metres and the vignette 0 to 100. A stick setting does nothing without VR stick movement.","section":"VR","slots":[{"default":"vignette","name":"setting","options":["seated","eye height","vignette","real room","stick walking","walk by hand","snap turning","smooth turning","turn angle","turn speed","stick teleport","teleport reach"],"type":"choice"},{"default":1.0,"name":"value","type":"number"}],"type_id":"vr_set"},
        {"category":"events","icon":"sliders-horizontal","kind":"reporter","label":"VR player's {setting}","purpose":"How the VR player is set up now: a number, with 1 and 0 for a switch that is on or off. Stick settings are 0 without VR stick movement.","returns":{"type":"number"},"section":"VR","slots":[{"default":"vignette","name":"setting","options":["seated","eye height","vignette","real room","stick walking","walk by hand","snap turning","smooth turning","turn angle","turn speed","stick teleport","teleport reach"],"type":"choice"}],"type_id":"vr_setting"},
        {"category":"events","icon":"trending-up","kind":"reporter","label":"{axis} speed of VR {part}","purpose":"How fast the player is moving their head or a controller themselves, metres a second along the world's axes. Walking, falling or climbing in the game isn't in it, so it can drive climbing, swinging arms or a push off a wall.","returns":{"type":"number"},"section":"VR","slots":[{"default":"x","name":"axis","options":["x","y","z"],"type":"choice"},{"default":"right hand","name":"part","options":["head","left hand","right hand"],"type":"choice"}],"type_id":"vr_velocity"},
        {"category":"events","icon":"hand","kind":"reporter","label":"how far VR {hand} squeezes its {control}","purpose":"How far a controller's grip or trigger is squeezed, 0 to 1. A bare hand's fist is the grip and its pinch the trigger.","returns":{"type":"number"},"section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"},{"default":"grip","name":"control","options":["grip","trigger"],"type":"choice"}],"type_id":"vr_squeeze"},
        {"category":"events","icon":"hand","kind":"reporter","label":"how far VR {hand} bends its {finger}","purpose":"How far a hand's finger is bent, from 0 straight to 1 in a fist, for a glove or a hand that moves like the player's own. Bare hands are seen by the headset; around a controller the index finger follows the trigger and the others the grip.","returns":{"type":"number"},"section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"},{"default":"index","name":"finger","options":["thumb","index","middle","ring","little"],"type":"choice"}],"type_id":"vr_finger"},
        {"category":"events","icon":"hand","kind":"reporter","label":"is VR {hand} without a controller?","purpose":"Whether the headset sees the player's bare hand instead of a controller. A fist works as the grip and a pinch as the trigger, but there are no sticks or buttons, and nothing to rumble.","returns":{"type":"bool"},"section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"vr_bare"},
        {"category":"events","icon":"eye","kind":"reporter","label":"does the VR player see their real room?","purpose":"Whether the player sees the room they are in behind the game: the VR player's real room setting is on, and their headset can show it.","returns":{"type":"bool"},"section":"VR","slots":[],"type_id":"vr_room"},
        {"category":"events","icon":"crosshair","kind":"statement","label":"aim VR teleport from {hand} up to {reach} metres","purpose":"Starts aiming a teleport along a curve from a hand and shows it to the player, until it is made or stopped. VR stick movement does this by itself; this is for a game with controls of its own.","section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"},{"default":8.0,"name":"reach","type":"number"}],"type_id":"vr_aim_teleport"},
        {"category":"events","icon":"x","kind":"statement","label":"stop aiming VR teleport","purpose":"Calls off the teleport being aimed.","section":"VR","slots":[],"type_id":"vr_stop_aiming"},
        {"category":"events","icon":"zap","kind":"statement","label":"make the aimed VR teleport","purpose":"Moves the VR player to where the teleport being aimed comes down, and stops aiming. Nowhere they can stand moves nobody.","section":"VR","slots":[],"type_id":"vr_teleport"},
        {"category":"events","icon":"crosshair","kind":"reporter","label":"does the aimed VR teleport land?","purpose":"Whether the teleport being aimed comes down on ground the player can stand on.","returns":{"type":"bool"},"section":"VR","slots":[],"type_id":"vr_can_teleport"},
        {"category":"events","icon":"move-3d","kind":"reporter","label":"{axis} of the aimed VR teleport","purpose":"Where the teleport being aimed comes down, for a game with rules of its own about where to; 0 while it lands nowhere.","returns":{"type":"number"},"section":"VR","slots":[{"default":"x","name":"axis","options":["x","y","z"],"type":"choice"}],"type_id":"vr_landing"},
        {"category":"events","icon":"hand","kind":"reporter","label":"actor in VR {hand}","purpose":"The id of the Grabbable actor a VR hand is holding, or empty for none.","returns":{"type":"text"},"section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"vr_holding"},
        {"category":"events","icon":"hand","kind":"reporter","label":"is {actor} held in VR?","purpose":"Whether either VR hand is holding the actor.","returns":{"type":"bool"},"section":"VR","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"vr_held"},
        {"category":"events","icon":"hand","kind":"reporter","label":"VR hand holding {actor}","purpose":"Which VR hand holds the actor, `left hand` or `right hand`, or empty for neither: put it in another VR block's hand so a tool answers the trigger of the hand it is in.","returns":{"type":"text"},"section":"VR","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"vr_holder"},
        {"category":"events","icon":"hand","kind":"statement","label":"make VR {hand} grab {actor}","purpose":"Puts a Grabbable actor in a VR hand, wherever it is, as if the hand had closed on it: at its grip point when it snaps, otherwise where it stands. The hand holds it until the grip opens, and nobody else's does any more. Does nothing without a headset.","section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"},{"default":"myself","name":"actor","type":"actor"}],"type_id":"vr_grab"},
        {"category":"events","icon":"hand","kind":"reporter","label":"actor VR {hand} can grab","purpose":"The id of the Grabbable actor a VR hand would pick up if it closed now, by touch or from afar, or empty for none.","returns":{"type":"text"},"section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"vr_reachable"},
        {"category":"events","icon":"hand","kind":"statement","label":"make VR {hand} call {actor}","purpose":"Has a Grabbable actor fly to a VR hand from wherever it is, colliding on the way. The hand catches it by closing its grip; it falls when it can't get there or nobody catches it. For calling things with a flick, a word or a button.","section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"},{"default":"myself","name":"actor","type":"actor"}],"type_id":"vr_call"},
        {"category":"events","icon":"hand","kind":"statement","label":"make VR {hand} let go","purpose":"Makes a VR hand drop what it holds, moving at the hand's speed. It can't pick anything up again until its grip opens.","section":"VR","slots":[{"default":"right hand","name":"hand","options":["left hand","right hand"],"type":"choice"}],"type_id":"vr_drop"},
        {"category":"events","icon":"wifi","kind":"statement","label":"open game to LAN","purpose":"Opens this run to LAN guests on the port in Project settings, up to its guest limit; each guest plays the next player. Needs multiplayer on in Project settings.","section":"Players","slots":[],"type_id":"host_lan"},
        {"category":"events","icon":"wifi-off","kind":"statement","label":"close LAN game","purpose":"Closes this run to LAN guests. They go back to their own game; the run carries on.","section":"Players","slots":[],"type_id":"close_lan"},
        {"category":"events","icon":"log-in","kind":"statement","label":"join LAN game {game}","purpose":"Leaves this run and joins a LAN game of the same build as the next player: a number from the games found (1 is the first), a game's name, or an invite.","section":"Players","slots":[{"default":"1","name":"game","type":"text"}],"type_id":"join_lan"},
        {"category":"events","icon":"search","kind":"reporter","label":"LAN games found","purpose":"How many LAN games of this build are announcing themselves nearby. Hosts announce when Project settings say so.","returns":{"type":"number"},"section":"Players","slots":[],"type_id":"lan_game_count"},
        {"category":"events","icon":"search","kind":"reporter","label":"name of LAN game {index}","purpose":"The name of one LAN game found, 1 for the first; empty past the end.","returns":{"type":"text"},"section":"Players","slots":[{"default":1.0,"name":"index","type":"number"}],"type_id":"lan_game_name"},
        {"category":"events","icon":"wifi","kind":"reporter","label":"hosting LAN game?","purpose":"Whether this run is open to LAN guests.","returns":{"type":"bool"},"section":"Players","slots":[],"type_id":"hosting_lan"},
        {"category":"motion","icon":"footprints","kind":"statement","label":"approach {target} at speed {speed} until within {within}, for up to {seconds} seconds","purpose":"Walks me up to an actor along a path and waits until I am really there or it is clear I won't be: ask have I arrived at, or how my approach went, next. Counts where physics left me, so pushing at a closed door or standing on the floor above isn't arriving. It ends early when nowhere near enough can be walked to. My Brain's own moves wait meanwhile, unless its tree has a Go on with approach step.","section":"Approaching","slots":[{"default":"Player","name":"target","type":"actor"},{"default":4.0,"name":"speed","type":"number"},{"default":1.0,"name":"within","type":"number"},{"default":10.0,"name":"seconds","type":"number"}],"type_id":"approach"},
        {"category":"motion","icon":"square","kind":"statement","label":"stop my approach","purpose":"Calls off the walk an approach block started. It can no longer arrive.","section":"Approaching","slots":[],"type_id":"stop_approach"},
        {"category":"motion","icon":"map-pin","kind":"reporter","label":"have I arrived at {target}?","purpose":"Whether my latest approach was to that actor and I got there.","returns":{"type":"bool"},"section":"Approaching","slots":[{"default":"Player","name":"target","type":"actor"}],"type_id":"arrived_at"},
        {"category":"motion","icon":"map-pin","kind":"reporter","label":"how my approach went","purpose":"My latest approach: walking, arrived, no route (nowhere near enough can be walked to), timed out, target gone or stopped. Empty before the first.","returns":{"type":"text"},"section":"Approaching","slots":[],"type_id":"approach_result"},
        {"category":"motion","icon":"map-pin","kind":"reporter","label":"is my approach over?","purpose":"Whether I am not walking an approach right now, however the last one went.","returns":{"type":"bool"},"section":"Approaching","slots":[],"type_id":"approach_over"},
        {"category":"actors","icon":"eye","kind":"reporter","label":"who the Brain of {actor} is after","purpose":"The id of the actor a Brain is after, or empty for nobody. A Brain that picks the nearest one it can see is after nobody while none is in sight.","returns":{"type":"text"},"section":"Characters","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"brain_target"},
        {"category":"actors","icon":"eye","kind":"reporter","label":"does the Brain of {actor} see its target?","purpose":"Whether a Brain had its target in sight on the last tick: in range, in its field of view and with nothing solid between. Its tree needs a sight step.","returns":{"type":"bool"},"section":"Characters","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"brain_sees"},
        {"category":"actors","icon":"eye","kind":"reporter","label":"{reading} of the last sighting by {actor}","purpose":"Where a Brain last saw its target, or how many seconds ago that was: -1 seconds with nothing remembered. It stays the place it was seen, wherever the target went since. The Brain's memory setting says how long it lasts.","returns":{"type":"number"},"section":"Characters","slots":[{"default":"seconds","name":"reading","options":["x","y","z","seconds"],"type":"choice"},{"default":"myself","name":"actor","type":"actor"}],"type_id":"last_seen"},
        {"category":"actors","icon":"eye-off","kind":"statement","label":"make {actor} forget its last sighting","purpose":"Clears where a Brain last saw its target, so it gives up the search. It remembers again as soon as it sees one.","section":"Characters","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"forget_last_seen"},
        {"category":"actors","icon":"hammer","kind":"statement","label":"ask for a {job} job with priority {priority}, waiting up to {seconds} seconds","purpose":"Asks for a free Job spot with this job and waits until I have one or time is up: job spot of myself is then its id, or empty. Only one actor has a spot at a time. The highest priority goes first, then whoever asked first; nobody is pushed off a spot. I let go of any other job I have.","section":"Jobs","slots":[{"default":"work","name":"job","type":"text"},{"default":0.0,"name":"priority","type":"number"},{"default":10.0,"name":"seconds","type":"number"}],"type_id":"claim_job"},
        {"category":"actors","icon":"log-out","kind":"statement","label":"make {actor} let go of its job","purpose":"Gives up an actor's Job spot, or its place in the queue, without finishing. A finish that comes later from that turn doesn't count.","section":"Jobs","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"release_job"},
        {"category":"actors","icon":"check","kind":"statement","label":"finish my job under claim {claim}","purpose":"Finishes the job I have and frees its spot, once: ask did my last finish count next. It counts only while the claim is still mine. Keep my claim in a variable when you start and give it here if something could take the job away meanwhile; empty is whatever claim I have now.","section":"Jobs","slots":[{"default":"","name":"claim","type":"text"}],"type_id":"finish_job"},
        {"category":"actors","icon":"check","kind":"reporter","label":"did my last finish count?","purpose":"Whether my latest finish my job was accepted. Give the reward only when it was.","returns":{"type":"bool"},"section":"Jobs","slots":[],"type_id":"job_finished"},
        {"category":"actors","icon":"hammer","kind":"reporter","label":"is my job request answered?","purpose":"Whether I am not waiting for a Job spot right now.","returns":{"type":"bool"},"section":"Jobs","slots":[],"type_id":"job_answered"},
        {"category":"actors","icon":"map-pin","kind":"reporter","label":"job spot of {actor}","purpose":"The id of the Job spot an actor has right now, or empty. Approach it, or read where it is.","returns":{"type":"text"},"section":"Jobs","slots":[{"default":"myself","name":"actor","type":"actor"}],"type_id":"job_spot"},
        {"category":"actors","icon":"hash","kind":"reporter","label":"my job claim","purpose":"The claim I have my Job spot under, or empty. Each turn at a spot has its own.","returns":{"type":"text"},"section":"Jobs","slots":[],"type_id":"my_claim"},
        {"category":"actors","icon":"user","kind":"reporter","label":"actor {role} at {spot}","purpose":"The id of the actor that has a Job spot now, or that last finished a job there, or empty.","returns":{"type":"text"},"section":"Jobs","slots":[{"default":"working","name":"role","options":["working","who last finished"],"type":"choice"},{"default":"myself","name":"spot","type":"actor"}],"type_id":"job_worker"},
    ]
    // END GENERATED verbs
    // ─── The palette (blockstitch's PalettePanel) ───────────────────────────
    // Blockloom's categories, between blockstitch's Flow and Data.
    readonly property var appCategories: [
        { id: "motion", name: "Motion", icon: "move", after: "control" },
        { id: "physics", name: "Physics", icon: "boxes", after: "motion" },
        { id: "looks", name: "Looks", icon: "palette", after: "physics" },
        { id: "world", name: "World", icon: "sun", after: "looks" },
        { id: "sound", name: "Sound", icon: "volume-2", after: "world" },
        { id: "actors", name: "Actors", icon: "copy", after: "sound" },
        { id: "interface", name: "Interface", icon: "layout-panel-top", after: "actors" },
        { id: "sensing", name: "Sensing", icon: "keyboard", after: "interface" }
    ].concat(pluginBlocks.length ? [{ id: "plugins", name: "Plugins", icon: "plug-zap" }] : [])
    // Every block and reporter once, in the order each category shows them.
    readonly property var baseSections: [
        { category: "events", title: "Starting", items: ["WhenStarted"] },
        { category: "events", title: "Input", items: ["WhenKeyPressed", "WhenClicked", "WhenTouched", "WhenActionPressed"] },
        { category: "events", title: "Scenes and clones", items: ["WhenSceneStarts", "WhenSceneEnds", "WhenCloned"] },
        { category: "events", title: "Messages", items: ["WhenMessage", "Broadcast"] },
        { category: "events", title: "In the world", items: ["WhenCollision", "WhenEnterRoom", "WhenWeather", "WhenSprouts", "WhenQualityDrops", "WhenParticles", "WhenMotor", "WhenGrabbed", "WhenAnimationEnds", "WhenAnimationMarker"] },
        { category: "events", title: "Cutscenes", items: ["WhenCutsceneSignal", "WhenCutsceneEnds"] },
        { category: "events", title: "Testing", items: ["WhenTestRuns"] },
        { category: "events", title: "Players", items: ["WhenPlayerJoins", "WhenPlayerLeaves", "PlayerCount", "PlayerConnected", "PlayerKeyDown"] },
        { category: "events", title: "Interface", items: ["WhenUiEvent", "WhenUiClicked", "WhenUiChanged"] },
        { category: "control", title: "", items: ["Wait", "WaitUntil", "If", "IfElse", "Repeat", "Forever", "While", "EscapeLoop", "ContinueLoop", "StopAll", "Return", "Timer"] },
        { category: "control", title: "Scenes and cutscenes", items: ["SwitchScene", "CurrentScene", "SceneNames", "PlayCutscene", "SkipCutscene", "IsCutscenePlaying", "CutsceneTime"] },
        { category: "control", title: "Pacing", items: ["SetTimeScale", "Hitstop", "PauseGame", "ResumeGame", "GamePaused"] },
        { category: "motion", title: "Moving", items: ["Move", "GoTo", "NavigateTo", "ChangePosition", "Glide"] },
        { category: "motion", title: "Turning", items: ["Turn", "SetRotation", "PointTowards"] },
        { category: "motion", title: "Size", items: ["SetScale"] },
        { category: "motion", title: "Tweens", items: ["TweenScale", "TweenRotation", "TweenColor", "StopTweens", "IsTweening"] },
        { category: "motion", title: "Where things are", items: ["MyPosition", "MyRotation", "MyLocalPosition", "ActorPosition", "ActorLocalPosition", "DistanceTo"] },
        { category: "physics", title: "Body", items: ["SetBody", "SetTrigger", "SetCollisionLayer", "SetCollisionMask", "SetGravity", "SetDensity", "SetMass"] },
        { category: "physics", title: "Forces", items: ["ApplyImpulse", "AddForce", "AddTorque", "SetVelocity"] },
        { category: "physics", title: "Characters", items: ["ControllerMove", "SetController", "MotorAct", "SetMotor", "ControllerNumber", "ControllerText", "MotorNumber", "MotorText"] },
        { category: "physics", title: "Joints", items: ["JointAct", "JointNumber"] },
        { category: "physics", title: "Queries", items: ["CastRay", "CastBall", "OverlapBall", "FindClosest", "RayHit", "RayDistance", "CircleHit", "QueryNumber", "QueryText"] },
        { category: "physics", title: "Reading", items: ["Velocity", "AngularVelocity", "Mass", "IsGrounded", "Touching", "IsTrigger", "CollisionLayer"] },
        { category: "looks", title: "Appearance", items: ["Say", "SetVisible", "SetColor", "SetEmissiveStrength", "SetSpriteDial", "SetLook2d"] },
        { category: "looks", title: "Animation", items: ["PlayAnimation", "StopAnimation", "SetAnimationSpeed", "FireAnimationTrigger", "SetRigSlot", "SetSlotTint", "SetIkTarget", "CurrentClip", "CurrentFrame", "AnimationPlaying"] },
        { category: "looks", title: "Particles and effects", items: ["BurstParticles", "SetEmitterDial", "SetTrailEnabled", "SetEmitterPlaying", "Fracture", "Splash", "PuffSmoke", "SpawnDecal", "FadeDecals", "ParticleCount", "ParticleEventCount", "ParticleEventPosition"] },
        { category: "looks", title: "Camera", items: ["SetCameraView", "SetCameraPitch", "SetCameraFov", "CameraShake", "SetLetterbox", "FadeScreen", "CameraPosition", "CameraDirection", "CameraZoom", "CameraAtBounds", "IsScreenShaking", "ScreenCover"] },
        { category: "world", title: "Lighting", items: ["SetExposure", "SetLightIntensity", "SetLightShadows", "SetShadowDistance", "EnableVolume", "SetVolumeWeight", "CaptureProbes", "LightLevel", "IsNight", "CastsShadows", "ActiveVolumes", "SceneLuminance"] },
        { category: "world", title: "Sky and weather", items: ["SetTimeOfDay", "AdvanceTime", "SetFogDensity", "SetClouds", "SetCloudLayer", "SetCloudDrift", "SetWind", "SetPrecipitation", "BlendWeather", "SetAurora", "StrikeLightning", "SetLightningRate", "Atmosphere", "TimeOfDay", "SunElevation", "CurrentWeather"] },
        { category: "world", title: "Water", items: ["SetWater", "WaterHeight", "Underwater"] },
        { category: "world", title: "Moisture", items: ["SetMoisture", "MoistureOf", "HasSprouted"] },
        { category: "world", title: "Levels", items: ["PaintTile", "SetParallax", "TileAt", "RoomContaining"] },
        { category: "world", title: "Rendering", items: ["SetRenderSetting", "SetHdrOutput", "SetPeakBrightness", "SetRayTracing", "SetGiBounces", "SetGiSamples", "CurrentQuality", "DlssAvailable", "IsHdrDisplay", "PeakBrightness", "IsRayTracing", "RayTracingAvailable", "FrameTime", "DrawCalls"] },
        { category: "sound", title: "", items: ["PlaySound", "PlaySoundAt", "StopSound", "StopEmitterSound", "RetuneEmitterSound", "SetScoreIntensity", "SetSoundVolume", "SetSoundPitch", "SetBusVolume", "SetReverb", "MuffleUnderwater", "SoundPlaying", "BusVolume"] },
        { category: "actors", title: "Clones and actors", items: ["CreateClone", "CreateActor", "DeleteActor", "IsClone", "NewActor", "ActorCount"] },
        { category: "actors", title: "Components", items: ["AttachComponent", "DetachComponent", "SetComponentField", "ComponentField", "SetParent", "MyParent"] },
        // The `show` blocks still load and run, but new work uses authored screens.
        { category: "interface", title: "Screens", items: ["OpenScreen", "CloseScreen"] },
        { category: "interface", title: "Changing", items: ["SetUiProp", "SetUiTheme", "SetElementTheme", "BindUi", "SetUiItems", "ScrollUi", "HideElement", "HideAllUi", "DeleteElement", "FocusElement", "ClearFocus"] },
        { category: "interface", title: "Reading", items: ["UiValue", "UiText", "UiSelectedIndex", "UiShown", "UiExists", "UiFocus"] },
        { category: "sensing", title: "Keyboard and mouse", items: ["KeyDown", "MouseDown", "MouseButtonDown", "MouseX", "MouseY", "MouseDeltaX", "MouseDeltaY", "MouseLocked", "SetMouseLocked"] },
        { category: "sensing", title: "Actions", items: ["ActionDown", "ActionPressed", "ActionReleased", "ActionValue", "BindAction", "ClearActionBindings"] },
        { category: "sensing", title: "Touch and gamepads", items: ["TouchCount", "TouchX", "TouchY", "GamepadConnected", "GamepadAxis", "GamepadButtonDown", "RumbleGamepad"] },
        { category: "data", title: "Variables", action: "makeVariable", items: ["@variables", "SetVariable", "ChangeVariable"] },
        { category: "data", title: "Saving and language", items: ["SaveVariable", "ClearSavedVariable", "SwitchSaveSlot", "DeleteSaveSlot", "SaveSlot", "SaveSlots", "SetLanguage", "Language", "LocalizedText"] },
        { category: "data", title: "Lists", action: "makeList", items: ["@lists"].concat(listOperatorKinds, listCommandTypes) },
        { category: "data", title: "Dicts", action: "makeDict", items: ["@dicts"].concat(dictOperatorKinds, dictCommandTypes) },
        { category: "operators", title: "Maths", items: ["Add", "Sub", "Mul", "Div", "Mod", "Round", "Math", "Random"] },
        { category: "operators", title: "Comparing", items: ["Eq", "Neq", "Gt", "Lt", "Gte", "Lte", "And", "Or", "Not", "True", "False"] },
        { category: "operators", title: "Text", items: ["Join", "Join3", "Length", "LetterOf", "IndexOf", "LastIndexOf", "Case", "NewLine", "Tab", "CurrentTime"] }
    ]
    readonly property var paletteSections: withVerbs(baseSections).concat(pluginSections)
    // The sensing reporters as PalettePanel lists host operators:
    // [op, result, arity], plus each plugin reporter with its own args.
    readonly property var extraOperators: {
        const arity = {};
        for (const d of hostDescriptors) arity[d.kind] = d.arity;
        return Object.keys(sensing).map(k => [k, sensing[k].result, arity[k] || 0]).concat(verbOperators, pluginOperators);
    }
    readonly property var listOperatorKinds: ["ListItem","ListItemNumber","ListAmount","ListLength","ListContains","ListItemExists","ListIsEmpty","ListAsJson"]
    readonly property var dictOperatorKinds: ["DictValue","DictHasKey","DictSize","DictKeys","DictAsJson","DictIsEmpty"]
    readonly property var listCommandTypes: ["AddToList","DeleteOfList","DeleteAllOfList","ShiftList","InsertIntoList","ReplaceItemOfList","ReverseList","LoadJsonIntoList"]
    readonly property var dictCommandTypes: ["SetDictValue","DeleteDictKey","DeleteAllOfDict","LoadJsonIntoDict"]

    // Plugin blocks share one instruction type (and reporters one operator),
    // but the palette lists entries by type. Each gets a stand-in name the
    // palette files it under; realType/realValue turn a dropped one back.
    readonly property string pluginStatementPrefix: "Plugin:"
    readonly property string pluginHatPrefix: "PluginHat:"
    readonly property string pluginReadPrefix: "PluginRead:"
    function pluginKey(entry) { return entry.plugin + "/" + entry.block.type_id; }
    readonly property var pluginSections: {
        const out = [];
        for (const entry of pluginBlocks) {
            const name = entry.block.kind === "reporter" ? pluginReadPrefix + pluginKey(entry)
                : (entry.block.kind === "hat" ? pluginHatPrefix : pluginStatementPrefix) + pluginKey(entry);
            let section = out.find(x => x.title === entry.block.category);
            if (!section) { section = { category: "plugins", title: entry.block.category, items: [] }; out.push(section); }
            section.items.push(name);
        }
        return out;
    }
    readonly property var pluginOperators: pluginBlocks.filter(e => e.block.kind === "reporter").map(entry => {
        const value = pluginValue(entry);
        return [pluginReadPrefix + pluginKey(entry), pluginIsBool(entry) ? "bool" : pluginResult(value), value.args.length, value.args];
    })
    function registerPluginEntries() {
        const rows = {}, prefabs = {}, ops = {};
        for (const entry of pluginBlocks) {
            const e = entry;
            if (e.block.kind === "reporter") {
                ops[pluginReadPrefix + pluginKey(e)] = { layout: pluginLayout, result: pluginResult };
            } else if (e.block.kind === "hat") {
                rows[pluginHatPrefix + pluginKey(e)] = { shape: "header", head: pluginHatHead, icon: "plug-zap" };
                prefabs[pluginHatPrefix + pluginKey(e)] = () => pluginFresh(e);
            } else {
                rows[pluginStatementPrefix + pluginKey(e)] = { head: pluginHead, icon: "plug-zap" };
                prefabs[pluginStatementPrefix + pluginKey(e)] = () => pluginFresh(e);
            }
        }
        BlockRegistry.registerRows(rows);
        BlockRegistry.registerPrefabs(prefabs);
        BlockRegistry.registerOperators(ops);
    }
    function realType(type) {
        if (String(type).indexOf(pluginHatPrefix) === 0) return "WhenPlugin";
        if (String(type).indexOf(pluginStatementPrefix) === 0) return "PluginBlock";
        if (String(type).indexOf(verbStatementPrefix) === 0) return "Verb";
        return type;
    }
    // A palette instruction or value as the backend knows it.
    function realInstruction(ins) {
        if (!ins || realType(ins.type) === ins.type) return ins;
        return Object.assign({}, ins, { type: realType(ins.type) });
    }
    function realValue(value) {
        if (!value || value.kind !== "Op") return value;
        if (String(value.op).indexOf(pluginReadPrefix) === 0) return Object.assign({}, value, { op: "PluginRead" });
        if (String(value.op).indexOf(verbReadPrefix) === 0) return Object.assign({}, value, { op: "Verb" });
        return value;
    }
    // What Details calls a palette entry.
    function labelFor(type) {
        const t = String(type);
        for (const prefix of [verbStatementPrefix, verbReadPrefix]) {
            if (t.indexOf(prefix) !== 0) continue;
            const schema = verbSchema(t.slice(prefix.length));
            return schema ? schema.purpose : t.slice(prefix.length);
        }
        for (const prefix of [pluginHatPrefix, pluginStatementPrefix, pluginReadPrefix])
            if (t.indexOf(prefix) === 0) return t.slice(prefix.length);
        return labels[t] || t;
    }

    // What the Details dialog says about a block.
    readonly property var labels: ({
        Fracture:"fracture an actor into debris", Splash:"make a water ripple", PuffSmoke:"puff advected smoke", SpawnDecal:"spawn a transient surface decal", FadeDecals:"fade decals in a radius",
        WhenStarted:"when the project starts", WhenKeyPressed:"when a key is pressed", WhenActionPressed:"when an input action is pressed",
        WhenTouched:"when the screen is touched", WhenClicked:"when I am clicked", WhenCollision:"when I touch", WhenMessage:"when I get a message", WhenTestRuns:"when a test runs", WhenPlayerJoins:"when a player joins", WhenPlayerLeaves:"when a player leaves", WhenAnimationEnds:"when an animation ends", WhenAnimationMarker:"when an animation reaches a marker", WhenEnterRoom:"when I enter a room",
        WhenQualityDrops:"when quality drops", SetRenderSetting:"set rendering quality", SetLook2d:"set a 2D look, camera or screen dial (ambient, post, zoom, shake, flash, cover)", WhenUiEvent:"when an interface event occurs", WhenCloned:"when I start as a clone", WhenParticles:"when my particles spawn, die or collide", WhenMotor:"when my character jumps, lands or leaves the ground", WhenGrabbed:"when a VR hand grabs or lets go of me", WhenUiClicked:"when an element is clicked", WhenUiChanged:"when an input is changed",
        WhenSceneStarts:"when scene starts", WhenSceneEnds:"when scene ends", WhenWeather:"when weather becomes", WhenSprouts:"when an actor sprouts", WhenCutsceneSignal:"when cutscene signal", WhenCutsceneEnds:"when cutscene ends", SwitchScene:"switch scene to", PlayCutscene:"play cutscene", SkipCutscene:"skip cutscene", CameraShake:"shake camera", SetTimeScale:"set time scale", Hitstop:"hitstop frames", SetLetterbox:"set letterbox", FadeScreen:"fade screen",
        BlockHeader:"block definition", Move:"move forward", GoTo:"go to", NavigateTo:"navigate to", ChangePosition:"change position",
        Glide:"glide to", TweenScale:"tween size", TweenRotation:"tween rotation", TweenColor:"tween color", StopTweens:"stop my tweens", PlayAnimation:"play animation", StopAnimation:"stop my animation", SetAnimationSpeed:"set animation speed", FireAnimationTrigger:"fire an animation trigger", SetRigSlot:"swap a rig slot", SetSlotTint:"tint a rig slot", SetIkTarget:"point a rig IK chain", SetSpriteDial:"set a sprite dial", Turn:"turn", SetRotation:"point in direction", PointTowards:"point towards", SetScale:"set size", SetBody:"set body",
        SetTrigger:"make me solid or a trigger", SetCollisionLayer:"set my collision layer", SetCollisionMask:"set my collision mask",
        ApplyImpulse:"push", AddForce:"add force", AddTorque:"add torque", ControllerMove:"move controller", SetController:"set controller", MotorAct:"motor", SetMotor:"set motor", JointAct:"joint", CastRay:"cast ray", CastBall:"cast ball", OverlapBall:"find in ball", FindClosest:"find closest", SetVelocity:"set velocity", SetGravity:"set gravity", SetDensity:"set density", SetMass:"set mass", Say:"say",
        SetVisible:"show or hide", SetColor:"set color", SetExposure:"set exposure", SetLightIntensity:"set my light brightness", SetEmissiveStrength:"set my glow", SetHdrOutput:"turn HDR output on or off", SetPeakBrightness:"set peak brightness", EnableVolume:"enable or disable a volume", SetVolumeWeight:"set a volume's weight", CaptureProbes:"capture light probes", SetShadowDistance:"set shadow distance", SetLightShadows:"turn my light's shadows on or off", SetRayTracing:"turn ray tracing on or off", SetGiBounces:"set GI bounces", SetGiSamples:"set GI samples", SetFogDensity:"set fog density", SetAurora:"set aurora", StrikeLightning:"strike lightning", SetLightningRate:"set lightning storm", SetWind:"set the wind", SetCloudDrift:"set cloud drift", SetClouds:"set clouds", SetCloudLayer:"set a cloud layer", SetWater:"set water level, chop or foam", SetMoisture:"set how wet an actor is", SetTimeOfDay:"set time of day", AdvanceTime:"advance time", SetPrecipitation:"set rain or snow", BlendWeather:"blend weather to a preset", PaintTile:"paint a tile", SetParallax:"set a layer's parallax", BurstParticles:"burst particles", SetEmitterDial:"set an emitter dial", SetTrailEnabled:"start or stop my trail", SetEmitterPlaying:"start or stop my particles", PlaySound:"play sound", PlaySoundAt:"play sound at an actor", StopSound:"stop sound", StopEmitterSound:"stop sound at an actor", RetuneEmitterSound:"retune sound at an actor", SetScoreIntensity:"set score intensity",
        SetSoundVolume:"set sound volume", SetSoundPitch:"set sound pitch", SetBusVolume:"set bus volume", SetReverb:"set reverb", MuffleUnderwater:"muffle a bus underwater", SetComponentField:"set a component field",
        SetCameraView:"set my camera view", SetCameraPitch:"set camera pitch", SetCameraFov:"set camera fov", AttachComponent:"attach a component",
        DetachComponent:"detach a component", SetParent:"attach me to an actor", CreateClone:"create a clone", CreateActor:"create an actor",
        DeleteActor:"delete an actor", Wait:"wait", WaitUntil:"wait until", If:"if", IfElse:"if else", Repeat:"repeat", Forever:"forever",
        While:"while", EscapeLoop:"break out of the loop", ContinueLoop:"next loop iteration", Broadcast:"broadcast", StopAll:"stop everything",
        SetMouseLocked:"lock or unlock the mouse", RumbleGamepad:"rumble the gamepad", BindAction:"bind an input to an action",
        ClearActionBindings:"clear all bindings of an action", ShowPanel:"show a panel", ShowLabel:"show a label", ShowButton:"show a button",
        ShowImage:"show an image", ShowInput:"show a text input", ShowSlider:"show a slider", ShowToggle:"show a toggle",
        ShowWidget:"show a widget", ShowList:"show a scrollable list", SetUiTheme:"set the ui theme", BindUi:"bind widget to value", SetUiItems:"set items of widget to value", ScrollUi:"scroll widget to value", SetElementTheme:"set theme of widget to value", SetUiProp:"set an element property", HideElement:"hide an element",
        HideAllUi:"hide all ui", OpenScreen:"open a screen", CloseScreen:"close a screen", DeleteElement:"delete an element", FocusElement:"focus an input", ClearFocus:"clear the focus",
        PauseGame:"pause the game", ResumeGame:"resume the game", SetVariable:"set a variable", ChangeVariable:"change a variable",
        SaveVariable:"save a variable", ClearSavedVariable:"clear a saved variable", SwitchSaveSlot:"switch save slot", DeleteSaveSlot:"delete a save slot", SetLanguage:"set the language", AddToList:"add to a list", DeleteOfList:"delete a list item",
        DeleteAllOfList:"clear a list", ShiftList:"shift a list", InsertIntoList:"insert into a list", ReplaceItemOfList:"replace a list item",
        ReverseList:"reverse a list", LoadJsonIntoList:"load JSON into a list", SetDictValue:"set a dict value", DeleteDictKey:"delete a dict key",
        DeleteAllOfDict:"clear a dict", LoadJsonIntoDict:"load JSON into a dict", CallBlock:"my block", BranchCallBlock:"my block", RunBranch:"run branch", Return:"return", PluginBlock:"plugin block", WhenPlugin:"when a plugin event occurs", PluginRead:"plugin reporter", Verb:"block"
    })

    Component.onCompleted: {
        BlockRegistry.registerRows(buildRows());
        BlockRegistry.registerDescriptors(hostDescriptors);
        const prefabs = {};
        for (const section of baseSections)
            for (const name of section.items)
                if (name[0] !== "@" && !sensing[name] && !BlockRegistry.descriptor(name))
                    prefabs[name] = (type => () => fresh(type))(name);
        BlockRegistry.registerPrefabs(prefabs);
        registerPluginEntries();
        registerVerbEntries();
        const ops = {};
        for (const kind in sensing) {
            const s = sensing[kind];
            ops[kind] = { prefix: s.prefix, infix: s.infix, suffix: s.suffix, result: s.result, enumArg: s.enumArg };
        }
        ops.PluginRead = { layout: pluginLayout, result: pluginResult };
        ops.Verb = { layout: verbLayout, result: verbResult };
        BlockRegistry.registerOperators(ops);
        BlockRegistry.blockMenu = [
            { id: "copy", text: "Copy block", icon: "copy" },
            { id: "copy-stack", text: "Copy from here down", icon: "layers" },
            { id: "note", text: "Add a note", icon: "message-square" }
        ];
        BlockRegistry.canvasMenu = [{ id: "paste", text: "Paste blocks", icon: "clipboard-paste" }];
    }
}
