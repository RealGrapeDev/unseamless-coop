//! Finds the game's task objects in a snapshot, so that whole tasks can be replayed without any recorded call.
//!
//! Layout (static, ELDEN RING 2.7.2.0; re-read 2026-12-28 from 0x1426D9530, 0x1426A2A60, 0x1426A2F30, 0x1426A4C10,
//! 0x1426A33F0 and 0x142659310). `M` = the task manager, `[0x1448642A0]`:
//! - `M+0x48` -> queues; `queues+0x18` -> head of a std::map from step id to group queue (node: left +0, parent +8,
//!   right +0x10, is-nil byte +0x19, step id +0x20, queue +0x28).
//! - group queue: `+0x30..+0x38` the registered tasks (24 bytes: task, functor or null, number); each frame they are
//!   copied into a deque at `+0x50` (map +0x58, map size +0x60, first +0x68, count +0x70), which one-shot tasks also use.
//! - A lane runs `task->vtable[2](task, &data)`, or `functor->vtable[1](functor, &data)` when there is a functor.
//!   `data` = {FD4Time vtable, f32 delta, step id at +0x10, lane at +0x14}.
//! - `M+0x40` -> the line runner; its `+0x78` -> step machine (step +0x18, state +0x1C). `M+0x50` -> worker pool,
//!   16-byte entries {worker, queue} from `+0x18` to `+0x20` (worker: index +0x28, busy +0x32).
//! - The group table `[0x144592F28]` has the 169 group objects from +8; a group's step id is at +0x54.

use crate::calls::{Call, RCX, RDX, RSP};
use crate::snap::Snap;

/// Where the pieces are, in the notes' addresses.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub manager: u64,
    pub groups: u64,
    /// `steps` rows of six group numbers.
    pub order: u64,
    pub steps: u64,
    /// The task time step of the frame, f32.
    pub delta: u64,
    pub time_vtable: u64,
}

/// The exe [`GAME`] belongs to (2.7.2.0).
pub const GAME_SHA256: &str = "f9118fea2cfd8fa3901e8060bfadb1552cb2471771ded8a5b662c4e298ffb328";

pub const GAME: Layout =
    Layout { manager: 0x1448642A0, groups: 0x144592F28, order: 0x142C084F0, steps: 137, delta: 0x143C69578, time_vtable: 0x1429CDE58 };

#[derive(Clone, Debug)]
pub struct Task {
    /// 0x00..=0xA8, or None for a step id outside the group table.
    pub group: Option<u8>,
    pub step_id: u32,
    /// Place in the frame: (step, lane) from the order table.
    pub place: Option<(u32, u32)>,
    /// The object the call gets, and the function called.
    pub object: u64,
    pub function: u64,
    pub functor: bool,
    /// Waiting in the queue of this frame rather than registered for good.
    pub queued: bool,
    pub class: Option<String>,
}

#[derive(Debug, Default)]
pub struct Walk {
    /// In frame order.
    pub tasks: Vec<Task>,
    pub delta: f32,
    /// Step and state of the step machine; -1 (as u32) between frames.
    pub machine: Option<(u32, u32)>,
    /// (index, busy) of each job worker.
    pub workers: Vec<(u32, bool)>,
}

pub fn walk(snap: &Snap, layout: &Layout) -> Result<Walk, String> {
    let at = |va: u64| snap.meta.from_notes(va);
    let manager = snap.u64(at(layout.manager)).filter(|m| *m != 0).ok_or("no task manager in this snapshot")?;
    let mut w = Walk { delta: f32::from_bits(snap.u32(at(layout.delta)).unwrap_or(0)), ..Default::default() };

    // Step id to group number, group number to place.
    let table = snap.u64(at(layout.groups)).unwrap_or(0);
    let group_of: std::collections::HashMap<u32, u8> = (0..169u8)
        .filter_map(|g| {
            let object = snap.u64(table + 8 + 8 * u64::from(g)).filter(|o| *o != 0)?;
            Some((snap.u32(object + 0x54)?, g))
        })
        .collect();
    let place_of = |g: u8| {
        (0..layout.steps * 6).find(|i| snap.u32(at(layout.order) + i * 4) == Some(g.into())).map(|i| ((i / 6) as u32, (i % 6) as u32))
    };

    let queues = snap.u64(manager + 0x48).ok_or("no task queues")?;
    let head = snap.u64(queues + 0x18).ok_or("no queue map")?;
    let mut stack = vec![snap.u64(head + 8).unwrap_or(head)];
    let mut seen = std::collections::HashSet::new();
    while let Some(node) = stack.pop() {
        if node == 0 || snap.u8(node + 0x19) != Some(0) || !seen.insert(node) || seen.len() > 10_000 {
            continue;
        }
        stack.extend([snap.u64(node), snap.u64(node + 0x10)].into_iter().flatten());
        let (Some(step_id), Some(queue)) = (snap.u32(node + 0x20), snap.u64(node + 0x28)) else { continue };
        let group = group_of.get(&step_id).copied();
        let place = group.and_then(place_of);
        let mut entries: Vec<(u64, bool)> = vec![];
        if let (Some(a), Some(b)) = (snap.u64(queue + 0x30), snap.u64(queue + 0x38))
            && b >= a
        {
            entries.extend((a..b).step_by(24).take(10_000).map(|e| (e, false)));
        }
        if let [Some(map), Some(size), Some(first), Some(count)] = [0x58, 0x60, 0x68, 0x70].map(|o| snap.u64(queue + o))
            && size.is_power_of_two()
        {
            entries.extend((0..count.min(10_000)).filter_map(|i| Some((snap.u64(map + 8 * ((first + i) & (size - 1)))?, true))));
        }
        let known = w.tasks.len();
        for (e, queued) in entries {
            let (Some(task), Some(functor)) = (snap.u64(e), snap.u64(e + 8)) else { continue };
            let (object, slot) = if functor != 0 { (functor, 8) } else { (task, 0x10) };
            let Some(vtable) = snap.u64(object) else { continue };
            let Some(function) = snap.u64(vtable + slot) else { continue };
            // A registered task that is already copied into this frame's queue.
            if queued && w.tasks[known..].iter().any(|t| t.object == object) {
                continue;
            }
            let class = snap.class(vtable);
            w.tasks.push(Task { group, step_id, place, object, function, functor: functor != 0, queued, class });
        }
    }
    w.tasks.sort_by_key(|t| (t.place.unwrap_or((u32::MAX, 0)), t.queued));

    w.machine = snap.u64(manager + 0x40).and_then(|r| snap.u64(r + 0x78)).and_then(|m| Some((snap.u32(m + 0x18)?, snap.u32(m + 0x1C)?)));
    if let Some(pool) = snap.u64(manager + 0x50)
        && let (Some(a), Some(b)) = (snap.u64(pool + 0x18), snap.u64(pool + 0x20))
        && b >= a
        && b - a <= 64 * 16
    {
        w.workers =
            (a..b).step_by(16).filter_map(|e| snap.u64(e)).filter_map(|t| Some((snap.u32(t + 0x28)?, snap.u8(t + 0x32)? != 0))).collect();
    }
    Ok(w)
}

impl Walk {
    /// The call a lane makes for a task.
    pub fn call(&self, snap: &Snap, layout: &Layout, t: &Task) -> Call {
        const DATA: usize = 0x100;
        let mut c = Call { name: t.name(), function: t.function, ..Default::default() };
        c.stack = vec![0; DATA + 0x20];
        let mut put = |at: usize, b: &[u8]| c.stack[DATA + at..DATA + at + b.len()].copy_from_slice(b);
        put(0, &snap.meta.from_notes(layout.time_vtable).to_le_bytes());
        put(8, &self.delta.to_le_bytes());
        put(0x10, &t.step_id.to_le_bytes());
        put(0x14, &t.place.map_or(0, |p| p.1).to_le_bytes());
        c.regs.int[RSP] = crate::host::STAGE_RSP;
        c.regs.int[RCX] = t.object;
        c.regs.int[RDX] = crate::host::STAGE_RSP + DATA as u64;
        c.thread = snap.meta.main_thread;
        c.frame = snap.meta.frame;
        c
    }
}

impl Task {
    pub fn name(&self) -> String {
        let group = self.group.map_or_else(|| format!("step id {}", self.step_id), |g| GROUPS[g as usize].to_string());
        format!("{group} {}", self.class.as_deref().unwrap_or("?"))
    }
}

/// CSTaskGroupIndex names, 0x00 to 0xA8.
#[rustfmt::skip]
pub const GROUPS: [&str; 169] = [
    "FrameBegin", "SteamThread0", "SteamThread1", "SteamThread2", "SteamThread3", "SteamThread4", "SteamThread5",
    "SystemStep", "ResStep", "PadStep", "GameFlowStep", "EndShiftWorldPosition", "GameMan", "TaskLineIdx_Sys",
    "TaskLineIdx_Test", "TaskLineIdx_NetworkFlowStep", "TaskLineIdx_InGame_InGameStep",
    "TaskLineIdx_InGame_InGameStayStep", "MovieStep", "RemoStep", "TaskLineIdx_InGame_MoveMapStep",
    "FieldArea_EndWorldAiManager", "EmkSystem_Pre", "EmkSystem_ConditionStatus", "EmkSystem_Post", "EventMan",
    "FlverResDelayDelectiionBegin", "TaskLineIdx_InGame_FieldAreaStep", "TaskLineIdx_InGame_TestNetStep",
    "TaskLineIdx_InGame_InGameMenuStep", "TaskLineIdx_InGame_TitleMenuStep", "TaskLineIdx_InGame_CommonMenuStep",
    "TaskLineIdx_FrpgNet_Sys", "TaskLineIdx_FrpgNet_Lobby", "TaskLineIdx_FrpgNet_ConnectMan",
    "TaskLineIdx_FrpgNet_Connect", "TaskLineIdx_FrpgNet_Other", "SfxMan", "FaceGenMan", "FrpgNetMan",
    "NetworkUserManager", "SessionManager", "BlockList", "LuaConsoleServer", "RmiMan", "ResMan", "SfxDebugger",
    "REMOTEMAN", "Geom_WaitActivateFade", "Geom_UpdateDraw", "Grass_BatchUpdate", "Grass_ResourceLoadKick",
    "Grass_ResourceLoad", "Grass_ResourceCleanup", "WorldChrMan_Respawn", "WorldChrMan_Prepare",
    "ChrIns_CalcUpdateInfo_PerfBegin", "ChrIns_CalcUpdateInfo", "ChrIns_CalcUpdateInfo_PerfEnd",
    "WorldChrMan_PrePhysics", "WorldChrMan_CalcOmissionLevel_Begin", "WorldChrMan_CalcOmissionLevel",
    "WorldChrMan_CalcOmissionLevel_End", "WorldChrMan_ConstructUpdateList", "WorldChrMan_ChrNetwork",
    "ChrIns_Prepare", "ChrIns_NaviCache", "ChrIns_AILogic_PerfBegin", "ChrIns_AILogic", "ChrIns_AILogic_PerfEnd",
    "AI_SimulationStep", "ChrIns_PreBehavior", "ChrIns_PreBehaviorSafe", "GeomModelInsCreatePartway_Begin",
    "HavokBehavior", "GeomModelInsCreatePartway_End", "ChrIns_BehaviorSafe", "ChrIns_PrePhysics_Begin",
    "ChrIns_PrePhysics", "ChrIns_PrePhysics_End", "NetFlushSendData", "ChrIns_PrePhysicsSafe",
    "ChrIns_RagdollSafe", "ChrIns_GarbageCollection", "GeomModelInsCreate", "AiBeginCollectGabage",
    "WorldChrMan_Update_RideCheck", "InGameDebugViewer", "LocationStep", "LocationUpdate_PrePhysics",
    "LocationUpdate_PrePhysics_Parallel", "LocationUpdate_PrePhysics_Post", "LocationUpdate_PostCloth",
    "LocationUpdate_PostCloth_Parallel", "LocationUpdate_PostCloth_Post", "LocationUpdate_DebugDraw",
    "EventCondition_BonfireNearEnemyCheck", "HavokWorldUpdate_Pre", "RenderingSystemUpdate",
    "HavokWorldUpdate_Post", "ChrIns_PreCloth", "ChrIns_PreClothSafe", "HavokClothUpdate_Pre_AddRemoveRigidBody",
    "HavokClothUpdate_Pre_ClothModelInsSafe", "HavokClothUpdate_Pre_ClothModelIns",
    "HavokClothUpdate_Pre_ClothManager", "CameraStep", "DrawParamUpdate", "GetNPAuthCode", "SoundStep",
    "HavokClothUpdate_Post_ClothManager", "HavokClothUpdate_Post_ClothModelIns",
    "HavokClothVertexUpdateFinishWait", "ChrIns_PostPhysics", "ChrIns_PostPhysicsSafe", "CSDistViewManager_Update",
    "HavokAi_SilhouetteGeneratorHelper_Begin", "WorldChrMan_PostPhysics", "GameFlowInGame_MoveMap_PostPhysics_0",
    "HavokAi_SilhouetteGeneratorHelper_End", "DmgMan_Pre", "DmgMan_ShapeCast", "DmgMan_Post",
    "GameFlowInGame_MoveMap_PostPhysics_1_Core0", "GameFlowInGame_MoveMap_PostPhysics_1_Core1",
    "GameFlowInGame_MoveMap_PostPhysics_1_Core2", "MenuMan", "WorldChrMan_Update_BackreadRequestPre",
    "ChrIns_Update_BackreadRequest", "WorldChrMan_Update_BackreadRequestPost", "HavokAi_World",
    "WorldAiManager_BeginUpdateFormation", "WorldAiManager_EndUpdateFormation", "GameFlowInGame_TestNet",
    "GameFlowInGame_InGameMenu", "GameFlowInGame_TitleMenu", "GameFlowInGame_CommonMenu", "GameFlowFrpgNet_Sys",
    "GameFlowFrpgNet_Lobby", "GameFlowFrpgNet_ConnectMan", "GameFlowFrpgNet_Connect", "GameFlowStep_Post",
    "ScaleformStep", "FlverResDelayDelectiionEnd", "Draw_Pre", "GraphicsStep", "DebugDrawMemoryBar", "DbgMenuStep",
    "DbgRemoteStep", "PlaylogSystemStep", "ReviewMan", "ReportSystemStep", "DbgDispStep", "DrawStep", "DrawBegin",
    "GameSceneDraw", "AdhocDraw", "DrawEnd", "Draw_Post", "SoundPlayLimitterUpdate", "BeginShiftWorldPosition",
    "FileStep", "FileStepUpdate_Begin", "FileStepUpdate_End", "Flip", "DelayDeleteStep", "AiEndCollectGabage",
    "RecordHeapStats", "FrameEnd",
];
