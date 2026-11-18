import java.lang.reflect.*;
import java.io.ByteArrayOutputStream;
import android.os.SystemClock;
import android.view.accessibility.AccessibilityInteractionClient;

public class PreflightFixture {
    static Class<?> owner, observation, gesture, capture;
    static Field field(String name) throws Exception {
        Field value = owner.getDeclaredField(name); value.setAccessible(true); return value;
    }
    static Object captured() throws Exception {
        Constructor<?> create = capture.getDeclaredConstructor(ByteArrayOutputStream.class, long.class, long.class);
        create.setAccessible(true); return create.newInstance(new ByteArrayOutputStream(), 0L, 1L);
    }
    static void reject(String stage, String reason) throws Exception {
        field("stage").set(null, stage); field("reason").set(null, reason);
        throw new IllegalStateException("controlled production preflight rejection");
    }
    public static void main(String[] args) throws Exception {
        owner = Class.forName("ru.voboost.installer.observation.Main");
        observation = Class.forName(owner.getName() + "$Preflight");
        gesture = Class.forName(owner.getName() + "$Gesture");
        capture = Class.forName(owner.getName() + "$Capture");
        Method run = owner.getDeclaredMethod("observeThenGesture", observation, gesture); run.setAccessible(true);
        int passed = 0;
        for (String scenario : new String[]{"stable", "anchor-then-stable", "count-then-stable", "identity-then-stable",
                "repeated-drift", "metadata-drift", "deadline", "target-drift", "expired-target", "input-failure", "readonly"}) {
            SystemClock.now = 0; field("deadline").setLong(null, 1000);
            AccessibilityInteractionClient.clears = 0; AccessibilityInteractionClient.fail = false;
            int[] reads = {0}, dispatches = {0}, inputs = {0};
            Object observed = Proxy.newProxyInstance(owner.getClassLoader(), new Class<?>[]{observation}, (proxy, method, values) -> {
                reads[0]++;
                if (scenario.equals("deadline")) { SystemClock.now = 1000; reject("nodes-fresh", "node-anchor-drift"); }
                if (scenario.equals("metadata-drift")) reject("metadata-after", "node-anchor-drift");
                if (scenario.equals("repeated-drift") || (scenario.endsWith("then-stable") && reads[0] == 1))
                    reject("nodes-fresh", scenario.startsWith("identity") ? "node-identity-drift"
                        : scenario.startsWith("count") ? "node-count-drift" : "node-anchor-drift");
                return captured();
            });
            Object action = Proxy.newProxyInstance(owner.getClassLoader(), new Class<?>[]{gesture}, (proxy, method, values) -> {
                dispatches[0]++;
                if (scenario.equals("target-drift")) reject("gesture", "gesture-target-live-drift");
                if (scenario.equals("expired-target")) reject("gesture", "gesture-snapshot-expired");
                inputs[0]++;
                if (scenario.equals("input-failure")) reject("gesture", "gesture-input-rejected");
                return null;
            });
            boolean failed = false;
            try { run.invoke(null, observed, scenario.equals("readonly") ? null : action); }
            catch (InvocationTargetException error) {
                if (!(error.getCause() instanceof IllegalStateException)) throw error; failed = true;
            }
            boolean expectedFailure = scenario.equals("repeated-drift") || scenario.equals("metadata-drift")
                || scenario.equals("deadline") || scenario.equals("target-drift") || scenario.equals("expired-target")
                || scenario.equals("input-failure");
            int expectedReads = scenario.endsWith("then-stable") || scenario.equals("repeated-drift") ? 2 : 1;
            int expectedDispatches = scenario.equals("repeated-drift") || scenario.equals("metadata-drift")
                || scenario.equals("deadline") || scenario.equals("readonly") ? 0 : 1;
            int expectedInputs = expectedDispatches == 0 || scenario.equals("target-drift") || scenario.equals("expired-target") ? 0 : 1;
            if (failed != expectedFailure || reads[0] != expectedReads || dispatches[0] != expectedDispatches || inputs[0] != expectedInputs
                    || AccessibilityInteractionClient.clears != expectedReads - 1 || field("deadline").getLong(null) != 1000)
                throw new AssertionError(scenario + " reads=" + reads[0] + " dispatches=" + dispatches[0] + " inputs=" + inputs[0]);
            passed++;
        }
        System.out.println(passed + " actual preflight coordinator scenarios passed");
    }
}
