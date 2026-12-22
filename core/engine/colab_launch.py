"""Starts Google's official colab-mcp with two adjustments: it opens our GPU notebook
instead of an empty one, and it binds one IPv4 port (upstream binds two different ones)."""
import sys
import colab_mcp
import colab_mcp.session as s

s.SCRATCH_PATH = sys.argv.pop(1)
s.UI_CONNECTION_TIMEOUT = 150.0
s.ColabWebSocketServer.__init__.__defaults__ = ("127.0.0.1",)
colab_mcp.main()
