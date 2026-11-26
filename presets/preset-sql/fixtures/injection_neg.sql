-- Safe parameterized query
SELECT id, email FROM accounts WHERE username = :username;
