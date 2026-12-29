#pragma once

#include "utilities/TaskQueue.hpp"

// Lapiz's steps in Unity's player loop, which all mods share. They run the global
// executor and the two moments below.
namespace Lapiz::Utilities::PlayerLoop {
    // After each physics step, where Unity resumes WaitForFixedUpdate.
    FrameStep& FixedUpdate();
    // Once a frame is rendered.
    FrameStep& EndOfFrame();
    // Adds the steps. Call once, on the main thread. What was queued before then waits
    // for it. Logs an error if it fails, and only the scoped executors work then.
    void Install();
    // Throws if Install failed.
    void RequireSteps();
}
