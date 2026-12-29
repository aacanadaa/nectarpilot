-- NectarPilot clean-room pattern: Pine Tree.
-- Sweeps the two lower tiers, then works upward with short aligned passes.
-- @Settings {"position": "bottom-left", "yaw": 0, "pitch": 12, "length": 28, "width": 14, "repetitions": 2, "backpackPercent": 85}

SetName("Pine Tree")
SetLength(28)
SetWidth(14)
SetRepetitions(2)
SetAlignment(12)
SetYaw(0)
SetPitch(12)
SetShiftLock(true)

local function sweep_tier(studs)
    Walk(Direction.Forward, studs)
    Walk({ Direction.Right, Direction.Backward }, studs * 0.35)
    Sleep(120)
    Walk(Direction.Backward, studs)
end

for i = 1, math.max(1, Pattern.Repetitions) do
    if Pattern.Interrupt then
        break
    end
    Status(string.format("pine tree tier %d/%d", i, Pattern.Repetitions))
    sweep_tier(Pattern.Length)
    Walk(Direction.Left, Pattern.Width * 0.5)
    Sleep(80)
end

KeyPress(Key.Space, 40)
Jump()
Walk(Direction.Right, Pattern.Alignment)
SetShiftLock(false)
Status("pine tree complete")
